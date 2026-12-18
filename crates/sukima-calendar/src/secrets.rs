//! Where secrets (OAuth client, refresh token) are kept.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{CalendarError, Result};

const SERVICE: &str = "sukima";

/// A secret store provided by the app, such as the Android Keystore (which
/// needs the Android runtime, so the app implements it).
pub trait SecretBackend: std::fmt::Debug + Send + Sync {
    fn get(&self, key: &str) -> std::result::Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> std::result::Result<(), String>;
    fn delete(&self, key: &str) -> std::result::Result<(), String>;
}

/// A place to keep secrets.
#[derive(Debug, Clone)]
pub enum SecretStore {
    /// The OS credential store (Windows Credential Manager, macOS Keychain,
    /// Secret Service on Linux).
    Keyring,
    /// A JSON file readable only by the user (mode 0600 on Unix). For systems
    /// without a credential store, such as WSL; only used when chosen explicitly.
    File(PathBuf),
    /// A store the app provides (Android).
    Custom(Arc<dyn SecretBackend>),
}

impl SecretStore {
    /// The store a device setting asks for: `file` keeps `secrets.json` next to
    /// the database, anything else uses the OS credential store.
    pub fn for_setting(kind: &str, db_path: &std::path::Path) -> Self {
        match (kind, db_path.parent()) {
            ("file", Some(dir)) => Self::File(dir.join("secrets.json")),
            _ => Self::Keyring,
        }
    }

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        match self {
            Self::Keyring => match entry(key)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(keyring_error(e)),
            },
            Self::File(path) => Ok(read_map(path)?.remove(key)),
            Self::Custom(b) => b.get(key).map_err(CalendarError::Keyring),
        }
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        match self {
            Self::Keyring => entry(key)?.set_password(value).map_err(keyring_error),
            Self::File(path) => {
                let mut map = read_map(path)?;
                map.insert(key.to_owned(), value.to_owned());
                write_map(path, &map)
            }
            Self::Custom(b) => b.set(key, value).map_err(CalendarError::Keyring),
        }
    }

    pub fn delete(&self, key: &str) -> Result<()> {
        match self {
            Self::Keyring => match entry(key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(keyring_error(e)),
            },
            Self::File(path) => {
                let mut map = read_map(path)?;
                if map.remove(key).is_some() {
                    write_map(path, &map)?;
                }
                Ok(())
            }
            Self::Custom(b) => b.delete(key).map_err(CalendarError::Keyring),
        }
    }
}

fn entry(key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, key).map_err(|e| match e {
        keyring::Error::NoDefaultStore
        | keyring::Error::NoStorageAccess(_)
        | keyring::Error::PlatformFailure(_) => CalendarError::NoKeyring(e.to_string()),
        other => keyring_error(other),
    })
}

fn keyring_error(e: keyring::Error) -> CalendarError {
    match e {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            CalendarError::NoKeyring(e.to_string())
        }
        other => CalendarError::Keyring(other.to_string()),
    }
}

fn read_map(path: &Path) -> Result<BTreeMap<String, String>> {
    match std::fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| CalendarError::SecretFormat(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

/// Writes atomically (temp file + rename), creating the file as 0600 on Unix.
fn write_map(path: &Path, map: &BTreeMap<String, String>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let json =
        serde_json::to_vec_pretty(map).map_err(|e| CalendarError::SecretFormat(e.to_string()))?;
    file.write_all(&json)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sukima-secrets-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("secrets.json")
    }

    #[test]
    fn file_store_round_trip() {
        let path = temp_path("roundtrip");
        let store = SecretStore::File(path.clone());
        assert_eq!(store.get("a").unwrap(), None);
        store.set("a", "1").unwrap();
        store.set("b", "2").unwrap();
        assert_eq!(store.get("a").unwrap().as_deref(), Some("1"));
        store.delete("a").unwrap();
        store.delete("missing").unwrap();
        assert_eq!(store.get("a").unwrap(), None);
        assert_eq!(store.get("b").unwrap().as_deref(), Some("2"));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn file_store_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_path("mode");
        SecretStore::File(path.clone()).set("k", "v").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn corrupt_file_is_an_error() {
        let path = temp_path("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        assert!(matches!(
            SecretStore::File(path.clone()).get("k"),
            Err(CalendarError::SecretFormat(_))
        ));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
