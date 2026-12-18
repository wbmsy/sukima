use std::marker::PhantomData;

use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::{Error, Result};

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> SukimaAndroid<R> {
    SukimaAndroid(PhantomData)
}

/// On the desktop every call is [`Error::Unsupported`].
#[derive(Debug)]
pub struct SukimaAndroid<R: Runtime>(PhantomData<fn() -> R>);

impl<R: Runtime> SukimaAndroid<R> {
    pub fn secret_get(&self, _key: &str) -> Result<Option<String>> {
        Err(Error::Unsupported)
    }
    pub fn secret_set(&self, _key: &str, _value: &str) -> Result<()> {
        Err(Error::Unsupported)
    }
    pub fn secret_delete(&self, _key: &str) -> Result<()> {
        Err(Error::Unsupported)
    }
    pub fn google_token(&self, _scopes: &[&str], _interactive: bool) -> Result<String> {
        Err(Error::Unsupported)
    }
    pub fn google_revoke(&self, _scopes: &[&str]) -> Result<()> {
        Err(Error::Unsupported)
    }
    pub fn widget_update(&self, _json: &str) -> Result<()> {
        Err(Error::Unsupported)
    }
    pub fn notices_schedule(&self, _json: &str) -> Result<()> {
        Err(Error::Unsupported)
    }
    pub fn notifications_permission(&self, _ask: bool) -> Result<String> {
        Err(Error::Unsupported)
    }
}
