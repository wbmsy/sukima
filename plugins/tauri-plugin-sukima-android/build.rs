//! Builds the Kotlin part (android/) into the app. The frontend calls no
//! commands of this plugin; only the app's Rust code does.

const COMMANDS: &[&str] = &[];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
