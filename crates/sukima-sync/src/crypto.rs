//! Key derivation (Argon2id) and record encryption (XChaCha20-Poly1305).

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::{Result, SyncError};

pub const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;

/// The symmetric key that encrypts every record. Derived from the
/// passphrase; cleared from memory when dropped and never printed.
#[derive(Clone)]
pub struct Key(Zeroizing<[u8; KEY_LEN]>);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

impl Key {
    /// For keeping the key in the OS credential store.
    pub fn to_base64(&self) -> Zeroizing<String> {
        Zeroizing::new(B64.encode(*self.0))
    }

    pub fn from_base64(s: &str) -> Result<Self> {
        let bytes = Zeroizing::new(
            B64.decode(s.trim())
                .map_err(|_| SyncError::BadKey("not base64".into()))?,
        );
        let array: [u8; KEY_LEN] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| SyncError::BadKey(format!("expected {KEY_LEN} bytes")))?;
        Ok(Self(Zeroizing::new(array)))
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&(*self.0).into())
    }
}

/// Argon2id parameters, kept on the server next to the salt so every device
/// derives the same key (written `argon2id;v=19;m=<KiB>;t=<passes>;p=<lanes>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl KdfParams {
    /// 64 MiB, 3 passes, 1 lane: well above the OWASP minimum, and still well
    /// under a second on a phone (it runs once per device, at setup).
    pub const DEFAULT: Self = Self {
        m_kib: 64 * 1024,
        t: 3,
        p: 1,
    };

    /// Limits for parameters read from the server, so a broken or hostile
    /// server cannot make a device allocate gigabytes or spin for minutes.
    const MAX_M_KIB: u32 = 1024 * 1024;
    const MAX_T: u32 = 20;
    const MAX_P: u32 = 8;

    pub fn parse(s: &str) -> Result<Self> {
        let bad = || SyncError::Kdf(s.to_owned());
        let mut parts = s.split(';');
        if parts.next() != Some("argon2id") || parts.next() != Some("v=19") {
            return Err(bad());
        }
        let mut field = |name: &str| -> Result<u32> {
            parts
                .next()
                .and_then(|p| p.strip_prefix(name))
                .and_then(|v| v.strip_prefix('='))
                .and_then(|v| v.parse().ok())
                .ok_or_else(bad)
        };
        let params = Self {
            m_kib: field("m")?,
            t: field("t")?,
            p: field("p")?,
        };
        if parts.next().is_some()
            || params.m_kib > Self::MAX_M_KIB
            || params.t > Self::MAX_T
            || params.p > Self::MAX_P
        {
            return Err(bad());
        }
        Ok(params)
    }
}

impl fmt::Display for KdfParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "argon2id;v=19;m={};t={};p={}",
            self.m_kib, self.t, self.p
        )
    }
}

/// Derives the record key from the passphrase.
pub fn derive_key(passphrase: &str, salt: &[u8], params: KdfParams) -> Result<Key> {
    let argon_params = argon2::Params::new(params.m_kib, params.t, params.p, Some(KEY_LEN))
        .map_err(|e| SyncError::Kdf(format!("{params}: {e}")))?;
    let argon = argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        argon_params,
    );
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, out.as_mut_slice())
        .map_err(|e| SyncError::Kdf(e.to_string()))?;
    Ok(Key(out))
}

pub fn random_salt() -> Result<Vec<u8>> {
    random_bytes(SALT_LEN)
}

fn random_bytes(n: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| SyncError::Random(e.to_string()))?;
    Ok(buf)
}

/// Encrypts with a fresh random nonce. `aad` is authenticated, not encrypted.
pub fn seal(key: &Key, aad: &[u8], plaintext: &[u8]) -> Result<([u8; NONCE_LEN], Vec<u8>)> {
    let nonce_bytes: [u8; NONCE_LEN] = random_bytes(NONCE_LEN)?
        .try_into()
        .map_err(|_| SyncError::Random("short nonce".into()))?;
    let ciphertext = key
        .cipher()
        .encrypt(
            &XNonce::from(nonce_bytes),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| SyncError::Decrypt("encryption failed".into()))?;
    Ok((nonce_bytes, ciphertext))
}

/// Decrypts and checks that neither the ciphertext nor `aad` was changed.
pub fn open(key: &Key, nonce: &[u8], aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>> {
    let nonce: [u8; NONCE_LEN] = nonce
        .try_into()
        .map_err(|_| SyncError::Protocol("nonce must be 24 bytes".into()))?;
    key.cipher()
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| SyncError::Decrypt("authentication failed".into()))
}

const KEY_CHECK_AAD: &[u8] = b"sukima key check v1";
const KEY_CHECK_TEXT: &[u8] = b"sukima";

/// A small ciphertext stored on the server so that a device can tell a wrong
/// passphrase from a right one before it touches any record.
pub fn key_check(key: &Key) -> Result<String> {
    let (nonce, ct) = seal(key, KEY_CHECK_AAD, KEY_CHECK_TEXT)?;
    let mut bytes = nonce.to_vec();
    bytes.extend_from_slice(&ct);
    Ok(B64.encode(bytes))
}

pub fn verify_key_check(key: &Key, check: &str) -> Result<()> {
    let bytes = B64
        .decode(check)
        .map_err(|_| SyncError::Protocol("key_check is not base64".into()))?;
    if bytes.len() <= NONCE_LEN {
        return Err(SyncError::Protocol("key_check is too short".into()));
    }
    let (nonce, ct) = bytes.split_at(NONCE_LEN);
    match open(key, nonce, KEY_CHECK_AAD, ct) {
        Ok(text) if text == KEY_CHECK_TEXT => Ok(()),
        _ => Err(SyncError::WrongPassphrase),
    }
}

pub fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

pub fn unb64(s: &str, what: &str) -> Result<Vec<u8>> {
    B64.decode(s)
        .map_err(|_| SyncError::Protocol(format!("{what} is not base64")))
}

/// Small parameters so tests run fast.
#[cfg(test)]
pub const FAST: KdfParams = KdfParams {
    m_kib: 64,
    t: 1,
    p: 1,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_passphrase_and_salt_give_the_same_key() {
        let a = derive_key("correct horse", b"0123456789abcdef", FAST).unwrap();
        let b = derive_key("correct horse", b"0123456789abcdef", FAST).unwrap();
        let c = derive_key("correct horsf", b"0123456789abcdef", FAST).unwrap();
        let d = derive_key("correct horse", b"0123456789abcdeX", FAST).unwrap();
        assert_eq!(*a.to_base64(), *b.to_base64());
        assert_ne!(*a.to_base64(), *c.to_base64());
        assert_ne!(*a.to_base64(), *d.to_base64());
    }

    #[test]
    fn known_argon2id_output() {
        // Same as the reference implementation:
        // `echo -n password | argon2 somesaltsomesalt -id -t 1 -k 64 -p 1 -l 32 -r`
        // A change of library or parameters that alters keys would lock every
        // user out of their synced data.
        let key = derive_key("password", b"somesaltsomesalt", FAST).unwrap();
        assert_eq!(
            *key.to_base64(),
            "55PWTvddWPUD1GMbKxSff4ASfF85k9ibHJt4HlHQtBM=",
            "derived key changed: existing sync data would become unreadable"
        );
    }

    #[test]
    fn seal_and_open_round_trip_and_detect_tampering() {
        let key = derive_key("pw", b"0123456789abcdef", FAST).unwrap();
        let (nonce, ct) = seal(&key, b"aad", b"hello").unwrap();
        assert_eq!(open(&key, &nonce, b"aad", &ct).unwrap(), b"hello");
        assert!(open(&key, &nonce, b"other aad", &ct).is_err());
        let mut flipped = ct.clone();
        flipped[0] ^= 1;
        assert!(open(&key, &nonce, b"aad", &flipped).is_err());
        let other = derive_key("pw2", b"0123456789abcdef", FAST).unwrap();
        assert!(open(&other, &nonce, b"aad", &ct).is_err());
        let (nonce2, _) = seal(&key, b"aad", b"hello").unwrap();
        assert_ne!(nonce, nonce2, "nonces must be fresh");
    }

    #[test]
    fn key_check_tells_right_from_wrong() {
        let key = derive_key("pw", b"0123456789abcdef", FAST).unwrap();
        let check = key_check(&key).unwrap();
        verify_key_check(&key, &check).unwrap();
        let wrong = derive_key("wrong", b"0123456789abcdef", FAST).unwrap();
        assert!(matches!(
            verify_key_check(&wrong, &check),
            Err(SyncError::WrongPassphrase)
        ));
    }

    #[test]
    fn key_base64_round_trip() {
        let key = derive_key("pw", b"0123456789abcdef", FAST).unwrap();
        let back = Key::from_base64(&key.to_base64()).unwrap();
        assert_eq!(*back.to_base64(), *key.to_base64());
        assert!(Key::from_base64("c2hvcnQ=").is_err());
        assert_eq!(format!("{key:?}"), "Key(…)");
    }

    #[test]
    fn kdf_params_parse_and_limits() {
        let s = KdfParams::DEFAULT.to_string();
        assert_eq!(s, "argon2id;v=19;m=65536;t=3;p=1");
        assert_eq!(KdfParams::parse(&s).unwrap(), KdfParams::DEFAULT);
        for bad in [
            "",
            "argon2i;v=19;m=65536;t=3;p=1",
            "argon2id;v=16;m=65536;t=3;p=1",
            "argon2id;v=19;m=65536;t=3",
            "argon2id;v=19;m=65536;t=3;p=1;x=1",
            "argon2id;v=19;m=99999999;t=3;p=1",
            "argon2id;v=19;m=65536;t=1000;p=1",
        ] {
            assert!(KdfParams::parse(bad).is_err(), "{bad:?}");
        }
    }
}
