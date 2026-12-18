use serde::{Deserialize, Serialize};
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

// Tauri hands the plugin API over by value.
#[allow(clippy::needless_pass_by_value)]
pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> crate::Result<SukimaAndroid<R>> {
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin("app.sukima.plugin", "SukimaPlugin")?;
    #[cfg(not(target_os = "android"))]
    let handle = {
        let _ = api;
        return Err(crate::Error::Unsupported);
    };
    Ok(SukimaAndroid(handle))
}

/// The Kotlin plugin.
#[allow(missing_debug_implementations)]
pub struct SukimaAndroid<R: Runtime>(PluginHandle<R>);

#[derive(Serialize)]
struct Key<'a> {
    key: &'a str,
}

#[derive(Serialize)]
struct KeyValue<'a> {
    key: &'a str,
    value: &'a str,
}

#[derive(Deserialize)]
struct MaybeValue {
    value: Option<String>,
}

#[derive(Deserialize)]
struct Empty {}

#[derive(Serialize)]
struct Empty2 {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Authorize<'a> {
    scopes: &'a [&'a str],
    interactive: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Token {
    access_token: String,
}

#[derive(Serialize)]
struct WidgetData<'a> {
    json: &'a str,
}

/// A task checked off on the widget.
#[derive(Debug, Clone, Deserialize)]
pub struct WidgetChecked {
    pub id: String,
    /// Milliseconds since the Unix epoch.
    pub at: i64,
}

#[derive(Serialize)]
struct NoticesData<'a> {
    json: &'a str,
}

#[derive(Serialize)]
struct Ask {
    ask: bool,
}

#[derive(Deserialize)]
struct PermissionState {
    /// `granted`, `denied`, `prompt` or `prompt-with-rationale`.
    notifications: Option<String>,
}

#[derive(Deserialize)]
struct CheckedList {
    items: Vec<WidgetChecked>,
}

impl<R: Runtime> SukimaAndroid<R> {
    pub fn secret_get(&self, key: &str) -> crate::Result<Option<String>> {
        let r: MaybeValue = self.0.run_mobile_plugin("secretGet", Key { key })?;
        Ok(r.value)
    }

    pub fn secret_set(&self, key: &str, value: &str) -> crate::Result<()> {
        let _: Empty = self
            .0
            .run_mobile_plugin("secretSet", KeyValue { key, value })?;
        Ok(())
    }

    pub fn secret_delete(&self, key: &str) -> crate::Result<()> {
        let _: Empty = self.0.run_mobile_plugin("secretDelete", Key { key })?;
        Ok(())
    }

    /// An access token for the Google scopes. With `interactive`, shows
    /// Google's consent screen when needed; without, fails instead.
    pub fn google_token(&self, scopes: &[&str], interactive: bool) -> crate::Result<String> {
        let r: Token = self.0.run_mobile_plugin(
            "googleAuthorize",
            Authorize {
                scopes,
                interactive,
            },
        )?;
        Ok(r.access_token)
    }

    /// Forgets the Google authorization (revokes access for this app).
    pub fn google_revoke(&self, scopes: &[&str]) -> crate::Result<()> {
        let _: Empty = self.0.run_mobile_plugin(
            "googleRevoke",
            Authorize {
                scopes,
                interactive: false,
            },
        )?;
        Ok(())
    }

    /// Takes the tasks checked off on the widget since the last call.
    pub fn widget_take_checked(&self) -> crate::Result<Vec<WidgetChecked>> {
        let r: CheckedList = self.0.run_mobile_plugin("widgetTakeChecked", Empty2 {})?;
        Ok(r.items)
    }

    /// Replaces the scheduled notifications with `json` (a list of
    /// `{id, at_ms, title, body, link}`).
    pub fn notices_schedule(&self, json: &str) -> crate::Result<()> {
        let _: Empty = self
            .0
            .run_mobile_plugin("noticesSchedule", NoticesData { json })?;
        Ok(())
    }

    /// Whether notifications may be shown (`granted`…); with `ask`, asks
    /// the user first when not decided yet. Blocks until answered.
    pub fn notifications_permission(&self, ask: bool) -> crate::Result<String> {
        let r: PermissionState = self
            .0
            .run_mobile_plugin("notificationsPermission", Ask { ask })?;
        Ok(r.notifications.unwrap_or_else(|| "denied".to_owned()))
    }

    /// Hands the widget new data and redraws it.
    pub fn widget_update(&self, json: &str) -> crate::Result<()> {
        let _: Empty = self
            .0
            .run_mobile_plugin("widgetUpdate", WidgetData { json })?;
        Ok(())
    }
}
