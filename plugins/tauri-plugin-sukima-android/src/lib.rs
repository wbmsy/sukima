//! The Android-only parts of sukima, written in Kotlin (`android/`):
//!
//! - secrets kept with a key in the Android Keystore
//! - Google authorization through Google Play services (an access token
//!   for each sync; no refresh token is stored on the phone)
//! - the month and task widgets on the home screen, which only draw the
//!   JSON that the app writes (the app computes everything); tasks checked
//!   off on the widget wait there until the app applies them
//! - notifications at times the app chooses (alarms set here, shown by a
//!   receiver even when the app is closed)
//!
//! The app calls these from Rust; nothing is exposed to the frontend.

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

mod error;
pub use error::{Error, Result};

#[cfg(mobile)]
mod mobile;
#[cfg(mobile)]
pub use mobile::{SukimaAndroid, WidgetChecked};

#[cfg(desktop)]
mod desktop;
#[cfg(desktop)]
pub use desktop::SukimaAndroid;

/// Access to the plugin from anything that holds the app.
pub trait SukimaAndroidExt<R: Runtime> {
    fn sukima_android(&self) -> &SukimaAndroid<R>;
}

impl<R: Runtime, T: Manager<R>> SukimaAndroidExt<R> for T {
    fn sukima_android(&self) -> &SukimaAndroid<R> {
        self.state::<SukimaAndroid<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("sukima-android")
        .setup(|app, api| {
            #[cfg(mobile)]
            let plugin = mobile::init(app, api)?;
            #[cfg(desktop)]
            let plugin = desktop::init(app, api);
            app.manage(plugin);
            Ok(())
        })
        .build()
}
