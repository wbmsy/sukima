//! Connecting a device and running one sync: push local changes, then pull.

use chrono::{DateTime, Utc};
use sukima_core::{Event, GapLog, SyncLocal, SyncRecord, Task};

use crate::crypto::{self, KdfParams, Key};
use crate::remote::{MAX_PULL, MAX_PUSH, Remote, ServerMeta, WireRecord};
use crate::{Result, SyncError};

/// Guard against a server that never says "no more".
const MAX_ROUNDS: usize = 1000;

/// What one sync did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Summary {
    /// Records sent to the server.
    pub sent: usize,
    /// Records received from the server (including this device's own).
    pub received: usize,
    /// Received records that changed something here.
    pub applied: usize,
}

/// Derives the key for a server from the passphrase and checks it.
///
/// The first device to connect sets up the server: it picks a random salt,
/// uses `params_if_new`, and stores a key check. Later devices read those and
/// get [`SyncError::WrongPassphrase`] if their passphrase differs.
pub fn connect<R: Remote>(remote: &R, passphrase: &str, params_if_new: KdfParams) -> Result<Key> {
    let mut meta = remote.meta()?;
    if meta.kdf_salt.is_none() {
        let salt = crypto::random_salt()?;
        let key = crypto::derive_key(passphrase, &salt, params_if_new)?;
        let ours = ServerMeta {
            kdf_salt: Some(crypto::b64(&salt)),
            kdf: Some(params_if_new.to_string()),
            key_check: Some(crypto::key_check(&key)?),
        };
        meta = remote.init_meta(&ours)?;
        if meta == ours {
            return Ok(key);
        }
        // Another device set it up at the same moment: use its settings.
    }
    let missing = |what: &str| SyncError::Protocol(format!("server meta has no {what}"));
    let salt = crypto::unb64(
        meta.kdf_salt
            .as_deref()
            .ok_or_else(|| missing("kdf_salt"))?,
        "kdf_salt",
    )?;
    let params = KdfParams::parse(meta.kdf.as_deref().ok_or_else(|| missing("kdf"))?)?;
    let key = crypto::derive_key(passphrase, &salt, params)?;
    crypto::verify_key_check(
        &key,
        meta.key_check
            .as_deref()
            .ok_or_else(|| missing("key_check"))?,
    )?;
    Ok(key)
}

/// Runs one sync: sends local changes, then applies everything new on the
/// server. Safe to interrupt: the cursor only moves with applied records.
pub fn sync<R: Remote, L: SyncLocal>(
    remote: &R,
    key: &Key,
    local: &mut L,
    now: DateTime<Utc>,
) -> Result<Summary> {
    let local_err = |e: L::Error| SyncError::Local(e.to_string());
    let mut summary = Summary::default();
    for _ in 0..MAX_ROUNDS {
        let batch = local.sync_outbox(MAX_PUSH).map_err(local_err)?;
        if batch.is_empty() {
            break;
        }
        let wire = batch
            .iter()
            .map(|r| encode(key, r))
            .collect::<Result<Vec<_>>>()?;
        remote.push(&wire)?;
        local.mark_sent(&batch).map_err(local_err)?;
        summary.sent += batch.len();
        if batch.len() < MAX_PUSH {
            break;
        }
    }
    let mut cursor = local.sync_cursor().map_err(local_err)?;
    for _ in 0..MAX_ROUNDS {
        let page = remote.pull(cursor, MAX_PULL)?;
        let records = page
            .records
            .iter()
            .map(|w| decode(key, w))
            .collect::<Result<Vec<_>>>()?;
        summary.received += records.len();
        if !records.is_empty() || page.next != cursor {
            summary.applied += local
                .apply_received(&records, page.next, now)
                .map_err(local_err)?;
        }
        if !page.more || page.next <= cursor {
            break;
        }
        cursor = page.next;
    }
    Ok(summary)
}

/// Authenticated data: binds the ciphertext to its id, kind and version, so
/// the server cannot swap ciphertexts between records or replay old ones
/// under a newer timestamp.
fn aad(id: &str, kind: &str, updated_at: &str) -> Vec<u8> {
    format!("sukima/v1\n{id}\n{kind}\n{updated_at}").into_bytes()
}

fn encode(key: &Key, record: &SyncRecord) -> Result<WireRecord> {
    let meta = record.meta();
    let (id, kind, updated_at) = (
        meta.id.to_string(),
        record.kind(),
        meta.updated_at.to_string(),
    );
    let plaintext = match record {
        SyncRecord::Task(t) => serde_json::to_vec(t),
        SyncRecord::Event(e) => serde_json::to_vec(e),
        SyncRecord::GapLog(g) => serde_json::to_vec(g),
    }
    .map_err(|e| SyncError::Protocol(e.to_string()))?;
    let (nonce, ciphertext) = crypto::seal(key, &aad(&id, kind, &updated_at), &plaintext)?;
    Ok(WireRecord {
        id,
        kind: kind.to_owned(),
        updated_at,
        deleted: meta.deleted,
        device_id: meta.device_id.to_string(),
        nonce: crypto::b64(&nonce),
        ciphertext: crypto::b64(&ciphertext),
    })
}

fn decode(key: &Key, wire: &WireRecord) -> Result<SyncRecord> {
    let nonce = crypto::unb64(&wire.nonce, "nonce")?;
    let ciphertext = crypto::unb64(&wire.ciphertext, "ciphertext")?;
    let plaintext = crypto::open(
        key,
        &nonce,
        &aad(&wire.id, &wire.kind, &wire.updated_at),
        &ciphertext,
    )?;
    let parse_err = |e: serde_json::Error| SyncError::Protocol(format!("record {}: {e}", wire.id));
    let record = match wire.kind.as_str() {
        "task" => SyncRecord::Task(serde_json::from_slice::<Task>(&plaintext).map_err(parse_err)?),
        "event" => {
            SyncRecord::Event(serde_json::from_slice::<Event>(&plaintext).map_err(parse_err)?)
        }
        "gap_log" => {
            SyncRecord::GapLog(serde_json::from_slice::<GapLog>(&plaintext).map_err(parse_err)?)
        }
        other => return Err(SyncError::Protocol(format!("unknown kind {other:?}"))),
    };
    let meta = record.meta();
    if meta.id.to_string() != wire.id || meta.updated_at.to_string() != wire.updated_at {
        return Err(SyncError::Protocol(format!(
            "record {} does not match its envelope",
            wire.id
        )));
    }
    Ok(record)
}

#[cfg(test)]
mod tests;
