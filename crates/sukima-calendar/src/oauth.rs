//! OAuth 2.0 for installed apps: authorization code flow with PKCE and a
//! loopback redirect (RFC 8252).

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::http::{agent, check, read_json};
use crate::urlenc::{encode_pairs, parse_query};
use crate::{CalendarError, Result};

/// Scopes requested at login (DESIGN.md 10章).
pub const SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    "https://www.googleapis.com/auth/calendar.events.owned",
    "https://www.googleapis.com/auth/calendar.events.readonly",
];

/// OAuth endpoints. Overridable for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub revoke: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
        }
    }
}

/// An OAuth client of type "Desktop app".
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientCredentials {
    pub client_id: String,
    pub client_secret: String,
}

impl fmt::Debug for ClientCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientCredentials")
            .field("client_id", &self.client_id)
            .field("client_secret", &"***")
            .finish()
    }
}

impl ClientCredentials {
    /// Parses the JSON file downloaded from the Google Cloud console.
    pub fn from_google_json(json: &str) -> Result<Self> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| CalendarError::ClientFile(e.to_string()))?;
        let Some(installed) = value.get("installed") else {
            return Err(CalendarError::ClientFile(
                "not a Desktop app client (no \"installed\" section)".into(),
            ));
        };
        let field = |name: &str| {
            installed[name]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| CalendarError::ClientFile(format!("missing {name}")))
        };
        Ok(Self {
            client_id: field("client_id")?,
            client_secret: field("client_secret")?,
        })
    }
}

/// PKCE verifier and its S256 challenge (RFC 7636).
#[derive(Clone, PartialEq, Eq)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pkce")
            .field("challenge", &self.challenge)
            .finish_non_exhaustive()
    }
}

impl Pkce {
    pub fn generate() -> Result<Self> {
        Ok(Self::from_verifier(random_token(32)?))
    }

    pub fn from_verifier(verifier: String) -> Self {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

/// `bytes` random bytes as unpadded base64url.
pub fn random_token(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| CalendarError::Io(std::io::Error::other(e)))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// Everything needed to start a login and check its result.
#[derive(Debug, Clone)]
pub struct AuthRequest {
    pub url: String,
    pub redirect_uri: String,
    pub state: String,
    pub pkce: Pkce,
}

pub fn authorization_request(
    endpoints: &Endpoints,
    client: &ClientCredentials,
    redirect_uri: &str,
) -> Result<AuthRequest> {
    let pkce = Pkce::generate()?;
    let state = random_token(16)?;
    let scope = SCOPES.join(" ");
    let query = encode_pairs(&[
        ("client_id", &client.client_id),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", &scope),
        ("code_challenge", &pkce.challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
        // Offline access with forced consent so Google always returns a refresh token.
        ("access_type", "offline"),
        ("prompt", "consent"),
    ]);
    Ok(AuthRequest {
        url: format!("{}?{query}", endpoints.auth),
        redirect_uri: redirect_uri.to_owned(),
        state,
        pkce,
    })
}

/// Extracts the authorization code from redirect parameters, checking `state`.
pub fn code_from_redirect(params: &BTreeMap<String, String>, state: &str) -> Result<String> {
    if let Some(error) = params.get("error") {
        return Err(CalendarError::Denied(error.clone()));
    }
    if params.get("state").map(String::as_str) != Some(state) {
        return Err(CalendarError::StateMismatch);
    }
    params
        .get("code")
        .cloned()
        .ok_or(CalendarError::MissingCode)
}

/// Parses a redirect URL pasted by the user (manual login).
pub fn parse_redirect_url(url: &str) -> BTreeMap<String, String> {
    parse_query(url.trim())
}

/// A one-shot HTTP listener on `127.0.0.1` for the OAuth redirect.
#[derive(Debug)]
pub struct Loopback {
    listener: TcpListener,
    pub redirect_uri: String,
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>sukima</title>\
<p style=\"font:16px sans-serif;margin:3em\">sukima: ログインの処理が終わりました。このタブを閉じて、ターミナルに戻ってください。";

impl Loopback {
    pub fn bind() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}"),
        })
    }

    /// Waits for the browser to hit the redirect URI and returns its query
    /// parameters. Requests without a query (e.g. `/favicon.ico`) are ignored.
    pub fn wait(&self, timeout: Duration) -> Result<BTreeMap<String, String>> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(params) = handle(stream)? {
                        return Ok(params);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(CalendarError::Timeout);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

fn handle(mut stream: TcpStream) -> Result<Option<BTreeMap<String, String>>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return Ok(None),
        }
    }
    let request = String::from_utf8_lossy(&buf);
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    if !target.contains('?') {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return Ok(None);
    }
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{DONE_PAGE}",
        DONE_PAGE.len()
    );
    let _ = stream.write_all(response.as_bytes());
    Ok(Some(parse_query(target)))
}

/// Token endpoint response.
#[derive(Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
    /// Present when the refresh token itself expires (apps in "Testing" status).
    pub refresh_token_expires_in: Option<u64>,
    pub scope: Option<String>,
}

impl fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenResponse")
            .field("expires_in", &self.expires_in)
            .field("has_refresh_token", &self.refresh_token.is_some())
            .field("refresh_token_expires_in", &self.refresh_token_expires_in)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

pub fn exchange_code(
    endpoints: &Endpoints,
    client: &ClientCredentials,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<TokenResponse> {
    let resp = agent().post(&endpoints.token).send_form([
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect_uri),
        ("client_id", &client.client_id),
        ("client_secret", &client.client_secret),
    ])?;
    read_json(resp)
}

pub fn refresh(
    endpoints: &Endpoints,
    client: &ClientCredentials,
    refresh_token: &str,
) -> Result<TokenResponse> {
    let resp = agent().post(&endpoints.token).send_form([
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", &client.client_id),
        ("client_secret", &client.client_secret),
    ])?;
    read_json(resp)
}

pub fn revoke(endpoints: &Endpoints, token: &str) -> Result<()> {
    let resp = agent()
        .post(&endpoints.revoke)
        .send_form([("token", token)])?;
    check(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc_7636_example() {
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(
            pkce.challenge,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn generated_values_are_random_and_url_safe() {
        let a = Pkce::generate().unwrap();
        let b = Pkce::generate().unwrap();
        assert_ne!(a.verifier, b.verifier);
        assert!(a.verifier.len() >= 43, "RFC 7636 minimum length");
        assert!(
            a.verifier
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        );
    }

    fn client() -> ClientCredentials {
        ClientCredentials {
            client_id: "id.apps.googleusercontent.com".into(),
            client_secret: "secret".into(),
        }
    }

    #[test]
    fn parses_desktop_client_json() {
        let json = r#"{"installed":{"client_id":"id.apps.googleusercontent.com","project_id":"p",
            "auth_uri":"https://accounts.google.com/o/oauth2/auth","client_secret":"secret",
            "redirect_uris":["http://localhost"]}}"#;
        assert_eq!(ClientCredentials::from_google_json(json).unwrap(), client());
        assert!(matches!(
            ClientCredentials::from_google_json(r#"{"web":{"client_id":"x","client_secret":"y"}}"#),
            Err(CalendarError::ClientFile(_))
        ));
        assert!(ClientCredentials::from_google_json("{").is_err());
        assert!(!format!("{:?}", client()).contains("secret\""));
    }

    #[test]
    fn authorization_url_has_pkce_and_offline_access() {
        let req = authorization_request(&Endpoints::default(), &client(), "http://127.0.0.1:5000")
            .unwrap();
        let q = parse_query(&req.url);
        assert!(
            req.url
                .starts_with("https://accounts.google.com/o/oauth2/v2/auth?")
        );
        assert_eq!(q["client_id"], "id.apps.googleusercontent.com");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5000");
        assert_eq!(q["code_challenge"], req.pkce.challenge);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], req.state);
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["scope"], SCOPES.join(" "));
        assert!(
            !req.url.contains("secret"),
            "client secret must not be in the URL"
        );
    }

    #[test]
    fn redirect_checks_state_and_errors() {
        let params = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        assert_eq!(
            code_from_redirect(&params(&[("code", "c"), ("state", "s")]), "s").unwrap(),
            "c"
        );
        assert!(matches!(
            code_from_redirect(&params(&[("code", "c"), ("state", "x")]), "s"),
            Err(CalendarError::StateMismatch)
        ));
        assert!(matches!(
            code_from_redirect(&params(&[("error", "access_denied"), ("state", "s")]), "s"),
            Err(CalendarError::Denied(_))
        ));
        assert!(matches!(
            code_from_redirect(&params(&[("state", "s")]), "s"),
            Err(CalendarError::MissingCode)
        ));
    }

    #[test]
    fn loopback_receives_the_redirect() {
        let lb = Loopback::bind().unwrap();
        let addr = lb.redirect_uri.trim_start_matches("http://").to_owned();
        let browser = std::thread::spawn(move || {
            let get = |path: &str| {
                let mut s = TcpStream::connect(&addr).unwrap();
                write!(s, "GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").unwrap();
                let mut body = String::new();
                s.read_to_string(&mut body).unwrap();
                body
            };
            let favicon = get("/favicon.ico");
            let page = get("/?state=s&code=4%2Fabc");
            (favicon, page)
        });
        let params = lb.wait(Duration::from_secs(10)).unwrap();
        let (favicon, page) = browser.join().unwrap();
        assert!(favicon.starts_with("HTTP/1.1 404"));
        assert!(page.contains("ログインの処理が終わりました"));
        assert_eq!(code_from_redirect(&params, "s").unwrap(), "4/abc");
    }

    #[test]
    fn loopback_times_out() {
        let lb = Loopback::bind().unwrap();
        assert!(matches!(
            lb.wait(Duration::from_millis(100)),
            Err(CalendarError::Timeout)
        ));
    }

    /// Serves one canned HTTP response and returns the request it received.
    fn one_shot_server(
        status: &str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let status = status.to_owned();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut req = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = s.read(&mut chunk).unwrap();
                req.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&req);
                if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .map(str::to_owned)
                        })
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if rest.len() >= len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            write!(
                s,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            String::from_utf8_lossy(&req).into_owned()
        });
        (url, handle)
    }

    #[test]
    fn exchange_sends_verifier_and_parses_tokens() {
        let (url, server) = one_shot_server(
            "200 OK",
            r#"{"access_token":"at","expires_in":3599,"refresh_token":"rt","refresh_token_expires_in":604799,"scope":"s","token_type":"Bearer"}"#,
        );
        let endpoints = Endpoints {
            token: url,
            ..Endpoints::default()
        };
        let tokens = exchange_code(
            &endpoints,
            &client(),
            "4/abc",
            "verifier",
            "http://127.0.0.1:1",
        )
        .unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /token"));
        let form = parse_query(request.split("\r\n\r\n").nth(1).unwrap());
        assert_eq!(form["grant_type"], "authorization_code");
        assert_eq!(form["code"], "4/abc");
        assert_eq!(form["code_verifier"], "verifier");
        assert_eq!(tokens.access_token, "at");
        assert_eq!(tokens.refresh_token.as_deref(), Some("rt"));
        assert_eq!(tokens.refresh_token_expires_in, Some(604_799));
        assert!(!format!("{tokens:?}").contains("\"at\""));
    }

    #[test]
    fn refresh_reports_revoked_tokens() {
        let (url, server) = one_shot_server(
            "400 Bad Request",
            r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
        );
        let endpoints = Endpoints {
            token: url,
            ..Endpoints::default()
        };
        assert!(matches!(
            refresh(&endpoints, &client(), "rt"),
            Err(CalendarError::InvalidGrant)
        ));
        server.join().unwrap();
    }
}
