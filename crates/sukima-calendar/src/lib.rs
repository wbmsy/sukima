//! Google Calendar integration: OAuth login, secret storage and the Calendar API.

mod error;
mod google;
mod http;
pub mod oauth;
pub mod remote;
mod secrets;
pub mod sync;
mod urlenc;

pub use error::CalendarError;
pub use google::{CalendarInfo, GoogleClient};
pub use oauth::{ClientCredentials, Endpoints, TokenResponse};
pub use remote::{GoogleEvent, RemoteCalendar};
pub use secrets::{SecretBackend, SecretStore};
pub use sync::{GoogleSync, LocalCache, SyncFailure, SyncReport};

/// Secret-store key for the OAuth client (id and secret, as JSON).
const CLIENT_KEY: &str = "google_client";
/// Secret-store key for the refresh token.
const REFRESH_TOKEN_KEY: &str = "google_refresh_token";

pub type Result<T> = std::result::Result<T, CalendarError>;

/// Google credentials kept in a [`SecretStore`].
#[derive(Debug, Clone)]
pub struct Auth {
    pub store: SecretStore,
    pub endpoints: Endpoints,
}

impl Auth {
    pub fn new(store: SecretStore) -> Self {
        Self {
            store,
            endpoints: Endpoints::default(),
        }
    }

    pub fn client(&self) -> Result<Option<ClientCredentials>> {
        self.store
            .get(CLIENT_KEY)?
            .map(|json| {
                serde_json::from_str(&json).map_err(|e| CalendarError::SecretFormat(e.to_string()))
            })
            .transpose()
    }

    pub fn save_client(&self, client: &ClientCredentials) -> Result<()> {
        let json = serde_json::to_string(client)
            .map_err(|e| CalendarError::SecretFormat(e.to_string()))?;
        self.store.set(CLIENT_KEY, &json)
    }

    pub fn refresh_token(&self) -> Result<Option<String>> {
        self.store.get(REFRESH_TOKEN_KEY)
    }

    pub fn save_refresh_token(&self, token: &str) -> Result<()> {
        self.store.set(REFRESH_TOKEN_KEY, token)
    }

    /// Revokes the refresh token at Google (best effort) and forgets it locally.
    /// The OAuth client stays stored so the next login needs no client file.
    pub fn logout(&self) -> Result<bool> {
        let Some(token) = self.refresh_token()? else {
            return Ok(false);
        };
        // A token that is already invalid cannot be revoked; forgetting it is enough.
        let _ = oauth::revoke(&self.endpoints, &token);
        self.store.delete(REFRESH_TOKEN_KEY)?;
        Ok(true)
    }

    /// Gets a fresh access token using the stored refresh token.
    pub fn access_token(&self) -> Result<TokenResponse> {
        let client = self.client()?.ok_or(CalendarError::NotLoggedIn)?;
        let refresh = self.refresh_token()?.ok_or(CalendarError::NotLoggedIn)?;
        oauth::refresh(&self.endpoints, &client, &refresh)
    }

    /// A Calendar API client with a fresh access token.
    pub fn google(&self) -> Result<GoogleClient> {
        Ok(GoogleClient::new(self.access_token()?.access_token))
    }
}

/// What a successful login reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginOutcome {
    /// Seconds until the refresh token expires (apps in "Testing" status);
    /// `None` when it does not expire.
    pub refresh_expires_in: Option<u64>,
    /// Requested scopes the user did not grant.
    pub missing_scopes: Vec<&'static str>,
}

impl Auth {
    /// Finishes a login from the browser's redirect parameters: checks the
    /// state, exchanges the code and saves the refresh token.
    pub fn finish_login(
        &self,
        client: &ClientCredentials,
        params: &std::collections::BTreeMap<String, String>,
        request: &oauth::AuthRequest,
    ) -> Result<LoginOutcome> {
        let code = oauth::code_from_redirect(params, &request.state)?;
        let tokens = oauth::exchange_code(
            &self.endpoints,
            client,
            &code,
            &request.pkce.verifier,
            &request.redirect_uri,
        )?;
        let refresh = tokens
            .refresh_token
            .as_deref()
            .ok_or(CalendarError::NoRefreshToken)?;
        self.save_refresh_token(refresh)?;
        let granted: Vec<&str> = tokens
            .scope
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        Ok(LoginOutcome {
            refresh_expires_in: tokens.refresh_token_expires_in,
            missing_scopes: oauth::SCOPES
                .iter()
                .copied()
                .filter(|s| !granted.contains(s))
                .collect(),
        })
    }

    /// Logs in through the browser with a loopback redirect. `open` receives
    /// the URL to show (open a browser, print it, …); then this waits up to
    /// `timeout` for Google to redirect back.
    pub fn login_in_browser(
        &self,
        client: &ClientCredentials,
        open: impl FnOnce(&str),
        timeout: std::time::Duration,
    ) -> Result<LoginOutcome> {
        let loopback = oauth::Loopback::bind()?;
        let request =
            oauth::authorization_request(&self.endpoints, client, &loopback.redirect_uri)?;
        open(&request.url);
        let params = loopback.wait(timeout)?;
        self.finish_login(client, &params, &request)
    }
}
