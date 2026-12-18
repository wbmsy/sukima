//! Google Calendar API v3 client.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::http::{agent, api_error, read_json};
use crate::remote::{EventPage, GoogleEvent, ListMode, RemoteCalendar};
use crate::urlenc::{encode, encode_pairs};
use crate::{CalendarError, Result};

const API_BASE: &str = "https://www.googleapis.com/calendar/v3";

/// A calendar in the user's calendar list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarInfo {
    pub id: String,
    #[serde(default)]
    pub summary: String,
    /// Name the user gave the calendar in their list, if any.
    #[serde(default)]
    pub summary_override: Option<String>,
    /// `owner`, `writer`, `reader` or `freeBusyReader`.
    pub access_role: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub background_color: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
}

impl CalendarInfo {
    pub fn name(&self) -> &str {
        self.summary_override.as_deref().unwrap_or(&self.summary)
    }

    /// Whether sukima may write events here (the `calendar.events.owned` scope
    /// covers calendars the user owns).
    pub fn writable(&self) -> bool {
        self.access_role == "owner"
    }
}

/// Calendar API client holding a short-lived access token.
pub struct GoogleClient {
    agent: ureq::Agent,
    access_token: String,
    base: String,
}

impl fmt::Debug for GoogleClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleClient")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
    next_page_token: Option<String>,
    #[serde(default)]
    next_sync_token: Option<String>,
}

impl GoogleClient {
    pub fn new(access_token: String) -> Self {
        Self::with_base(access_token, API_BASE.to_owned())
    }

    /// For tests against a local server.
    pub fn with_base(access_token: String, base: String) -> Self {
        Self {
            agent: agent(),
            access_token,
            base,
        }
    }

    fn get<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let resp = self
            .agent
            .get(&self.url(path, query))
            .header("Authorization", &self.bearer())
            .call()?;
        read_json(resp)
    }

    /// All calendars in the user's list, following pagination.
    pub fn calendar_list(&self) -> Result<Vec<CalendarInfo>> {
        let mut all = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![("maxResults", "250")];
            if let Some(t) = &token {
                query.push(("pageToken", t));
            }
            let page: Page<CalendarInfo> = self.get("/users/me/calendarList", &query)?;
            all.extend(page.items);
            match page.next_page_token {
                Some(t) => token = Some(t),
                None => break,
            }
        }
        Ok(all)
    }
}

fn events_path(calendar_id: &str) -> String {
    format!("/calendars/{}/events", encode(calendar_id))
}

fn event_path(calendar_id: &str, event_id: &str) -> String {
    format!("{}/{}", events_path(calendar_id), encode(event_id))
}

/// Maps statuses with a meaning for single-event requests.
fn event_result<T: serde::de::DeserializeOwned>(
    mut resp: ureq::http::Response<ureq::Body>,
) -> Result<T> {
    match resp.status().as_u16() {
        404 | 410 => Err(CalendarError::NotFound),
        412 => Err(CalendarError::Conflict),
        200..300 => read_json(resp),
        status => {
            let body = resp.body_mut().read_to_string().unwrap_or_default();
            Err(api_error(status, &body))
        }
    }
}

impl GoogleClient {
    fn url(&self, path: &str, query: &[(&str, &str)]) -> String {
        if query.is_empty() {
            format!("{}{path}", self.base)
        } else {
            format!("{}{path}?{}", self.base, encode_pairs(query))
        }
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.access_token)
    }

    fn json_body(body: &serde_json::Value) -> Result<String> {
        serde_json::to_string(body).map_err(|e| CalendarError::Decode(e.to_string()))
    }
}

impl RemoteCalendar for GoogleClient {
    fn list_events(&self, calendar_id: &str, mode: ListMode<'_>) -> Result<EventPage> {
        let time_min;
        let mut base = vec![("singleEvents", "true"), ("maxResults", "2500")];
        match mode {
            ListMode::Full { time_min: t } => {
                time_min = t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                base.push(("timeMin", &time_min));
            }
            ListMode::Incremental { sync_token } => base.push(("syncToken", sync_token)),
        }
        let mut out = EventPage::default();
        let mut page_token: Option<String> = None;
        loop {
            let mut query = base.clone();
            if let Some(t) = &page_token {
                query.push(("pageToken", t));
            }
            let mut resp = self
                .agent
                .get(&self.url(&events_path(calendar_id), &query))
                .header("Authorization", &self.bearer())
                .call()?;
            if resp.status().as_u16() == 410 {
                let _ = resp.body_mut().read_to_string();
                return Err(CalendarError::SyncTokenExpired);
            }
            let page: Page<GoogleEvent> = read_json(resp)?;
            out.events.extend(page.items);
            if page.next_page_token.is_none() {
                out.next_sync_token = page.next_sync_token;
                return Ok(out);
            }
            page_token = page.next_page_token;
        }
    }

    fn get_event(&self, calendar_id: &str, event_id: &str) -> Result<GoogleEvent> {
        let resp = self
            .agent
            .get(&self.url(&event_path(calendar_id, event_id), &[]))
            .header("Authorization", &self.bearer())
            .call()?;
        event_result(resp)
    }

    fn insert_event(&self, calendar_id: &str, body: &serde_json::Value) -> Result<GoogleEvent> {
        let resp = self
            .agent
            .post(&self.url(&events_path(calendar_id), &[]))
            .header("Authorization", &self.bearer())
            .content_type("application/json")
            .send(Self::json_body(body)?)?;
        event_result(resp)
    }

    fn patch_event(
        &self,
        calendar_id: &str,
        event_id: &str,
        body: &serde_json::Value,
        if_match: Option<&str>,
    ) -> Result<GoogleEvent> {
        let mut req = self
            .agent
            .patch(&self.url(&event_path(calendar_id, event_id), &[]))
            .header("Authorization", &self.bearer())
            .content_type("application/json");
        if let Some(etag) = if_match {
            req = req.header("If-Match", etag);
        }
        event_result(req.send(Self::json_body(body)?)?)
    }

    fn delete_event(&self, calendar_id: &str, event_id: &str) -> Result<()> {
        let mut resp = self
            .agent
            .delete(&self.url(&event_path(calendar_id, event_id), &[]))
            .header("Authorization", &self.bearer())
            .call()?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        match status {
            200..300 => Ok(()),
            404 | 410 => Err(CalendarError::NotFound),
            _ => Err(api_error(status, &body)),
        }
    }

    fn move_event(&self, from: &str, event_id: &str, to: &str) -> Result<GoogleEvent> {
        let path = format!("{}/move", event_path(from, event_id));
        let resp = self
            .agent
            .post(&self.url(&path, &[("destination", to)]))
            .header("Authorization", &self.bearer())
            .send_empty()?;
        event_result(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_calendar_list_entries() {
        let page: Page<CalendarInfo> = serde_json::from_str(
            r##"{"kind":"calendar#calendarList","items":[
              {"id":"me@example.com","summary":"me@example.com","accessRole":"owner","primary":true,"backgroundColor":"#9fe1e7","timeZone":"Asia/Tokyo"},
              {"id":"ja.japanese#holiday@group.v.calendar.google.com","summary":"日本の祝日","summaryOverride":"祝日","accessRole":"reader"}
            ]}"##,
        )
        .unwrap();
        assert_eq!(page.items.len(), 2);
        assert!(page.items[0].primary && page.items[0].writable());
        assert_eq!(page.items[1].name(), "祝日");
        assert!(!page.items[1].writable());
        assert_eq!(page.next_page_token, None);
    }
}
