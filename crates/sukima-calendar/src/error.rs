/// Errors from the calendar integration.
#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    #[error("the OS credential store is unavailable: {0}")]
    NoKeyring(String),
    #[error("credential store error: {0}")]
    Keyring(String),
    #[error("invalid stored secret: {0}")]
    SecretFormat(String),
    #[error("invalid OAuth client file: {0}")]
    ClientFile(String),
    #[error("not logged in to Google")]
    NotLoggedIn,
    #[error("authorization was denied: {0}")]
    Denied(String),
    #[error("OAuth state did not match; the login may have been tampered with")]
    StateMismatch,
    #[error("the redirect did not contain an authorization code")]
    MissingCode,
    #[error("Google did not return a refresh token")]
    NoRefreshToken,
    #[error("timed out waiting for the browser")]
    Timeout,
    #[error("the refresh token is expired or revoked")]
    InvalidGrant,
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("Google returned {status}: {message}")]
    Api { status: u16, message: String },
    #[error("unexpected response: {0}")]
    Decode(String),
    #[error("the sync token expired; a full sync is needed")]
    SyncTokenExpired,
    #[error("the event was changed on Google since it was read")]
    Conflict,
    #[error("the event no longer exists on Google")]
    NotFound,
    #[error("local database: {0}")]
    Local(Box<dyn std::error::Error + Send + Sync>),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl From<ureq::Error> for CalendarError {
    fn from(e: ureq::Error) -> Self {
        Self::Http(e.to_string())
    }
}
