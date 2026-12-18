//! End-to-end encrypted sync with the sukima sync server (`server/`).
//!
//! Records are encrypted here, on the device, with a key derived from the
//! user's passphrase. The server only stores ciphertext; nothing in this
//! crate or the server ever sends the key or the passphrase anywhere.

mod crypto;
mod engine;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod remote;

pub use crypto::{KdfParams, Key};
pub use engine::{Summary, connect, sync};
pub use remote::{
    HttpRemote, MAX_PULL, MAX_PUSH, PullPage, Remote, ServerMeta, WireRecord, check_url,
};

/// Errors from the sync.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("could not reach the sync server: {0}")]
    Http(String),
    #[error("the sync server did not accept the token")]
    Unauthorized,
    #[error("sync server error {status}: {message}")]
    Api { status: u16, message: String },
    #[error("the passphrase is not the one this sync server was set up with")]
    WrongPassphrase,
    #[error("a record could not be decrypted (wrong key, or the data was changed): {0}")]
    Decrypt(String),
    #[error("unexpected data from the sync server: {0}")]
    Protocol(String),
    #[error("unsupported key derivation parameters: {0}")]
    Kdf(String),
    #[error("invalid sync key: {0}")]
    BadKey(String),
    #[error("the sync server URL must start with https:// (got {0:?})")]
    BadUrl(String),
    #[error("no random numbers available: {0}")]
    Random(String),
    #[error("local database: {0}")]
    Local(String),
}

pub type Result<T> = std::result::Result<T, SyncError>;

/// Shortest passphrase accepted when setting up a new sync server.
pub const MIN_PASSPHRASE_CHARS: usize = 10;

/// Names of the secrets a device keeps in its secret store (OS credential
/// store) for the sync. The server URL is not secret and lives in the database.
pub mod secret_keys {
    /// The bearer token for the sync server.
    pub const TOKEN: &str = "sync_token";
    /// The record key derived from the passphrase (base64). The passphrase
    /// itself is never stored.
    pub const KEY: &str = "sync_key";
}
