//! HTTP helpers on top of `ureq`.

use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::{CalendarError, Result};

/// An agent that returns 4xx/5xx responses instead of failing, so error bodies
/// can be read.
pub fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    ureq::Agent::new_with_config(config)
}

/// Reads a JSON body, turning non-2xx statuses into errors.
pub fn read_json<T: DeserializeOwned>(mut resp: ureq::http::Response<ureq::Body>) -> Result<T> {
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string()?;
    if !(200..300).contains(&status) {
        return Err(api_error(status, &body));
    }
    serde_json::from_str(&body).map_err(|e| CalendarError::Decode(e.to_string()))
}

/// Checks the status of a response whose body is not needed.
pub fn check(mut resp: ureq::http::Response<ureq::Body>) -> Result<()> {
    let status = resp.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(());
    }
    let body = resp.body_mut().read_to_string().unwrap_or_default();
    Err(api_error(status, &body))
}

/// Builds an error from an OAuth (`{"error":"..."}`) or API
/// (`{"error":{"message":"..."}}`) error body.
pub fn api_error(status: u16, body: &str) -> CalendarError {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let error = &json["error"];
    if error.as_str() == Some("invalid_grant") {
        return CalendarError::InvalidGrant;
    }
    let message = error
        .as_str()
        .map(|code| match json["error_description"].as_str() {
            Some(desc) => format!("{code}: {desc}"),
            None => code.to_owned(),
        })
        .or_else(|| error["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(200).collect());
    CalendarError::Api { status, message }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_and_api_errors() {
        assert!(matches!(
            api_error(
                400,
                r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#
            ),
            CalendarError::InvalidGrant
        ));
        match api_error(
            401,
            r#"{"error":"invalid_client","error_description":"Unauthorized"}"#,
        ) {
            CalendarError::Api { status, message } => {
                assert_eq!(status, 401);
                assert_eq!(message, "invalid_client: Unauthorized");
            }
            other => panic!("{other:?}"),
        }
        match api_error(
            403,
            r#"{"error":{"code":403,"message":"Insufficient Permission"}}"#,
        ) {
            CalendarError::Api { message, .. } => assert_eq!(message, "Insufficient Permission"),
            other => panic!("{other:?}"),
        }
        match api_error(502, "<html>bad gateway</html>") {
            CalendarError::Api { message, .. } => assert_eq!(message, "<html>bad gateway</html>"),
            other => panic!("{other:?}"),
        }
    }
}
