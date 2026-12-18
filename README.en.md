# sukima

[日本語](README.md)

![sukima preview](docs/images/preview.jpg)

A local-first schedule & task system designed to automatically detect free "gaps" between events and suggest tasks that fit the available duration, location, and energy level.

Built with Rust (Cargo workspace), Tauri 2 (Linux / Windows / Android), CLI, and a self-hosted Cloudflare Worker for end-to-end encrypted sync.

> [!NOTE]
> **Self-hosted by design.**
> No hosted sync server or shared Google OAuth app is provided. You can use `sukima` purely offline on a single device with no external accounts. When you want multi-device sync or Google Calendar integration, you deploy your own Cloudflare Worker + D1 and/or create your own Google Cloud OAuth client (both fit within their free tiers).
>
> **UI & Docs Language:** The application UI, CLI messages, and detailed setup guides under `docs/` and `server/` are currently written in Japanese.

---

## Features

- **Automatic Gap Detection & Timelines (Day / Week / Month)**
  - Computes free gaps inside your active hours with configurable pre/post-event buffers and minimum gap length
  - Supports multi-day events, all-day events, overlapping event layout, and swipe navigation
- **Rule-Based Task Suggestions**
  - Scores unscheduled tasks by duration fit, place (`anywhere` / `home` / `out`), energy (`low` / `mid` / `high`), priority, and age, returning top 3 recommendations with explanations
- **Local-First Architecture**
  - Every view renders directly from local SQLite (WAL); network calls never block UI rendering
  - Core logic lives in Rust; Svelte 5 frontend and Kotlin Android widgets handle presentation and input only
- **Two-Way Google Calendar Sync (Optional)**
  - Each device talks directly to the Google Calendar API via your own OAuth client
  - Choose per event between a Google Calendar or a private `sukima`-only calendar (never uploaded to Google)
- **End-to-End Encrypted Device Sync (Optional)**
  - Derives an encryption key from your passphrase with Argon2id and encrypts records client-side with XChaCha20-Poly1305 before pushing to your Cloudflare Worker + D1
  - The server holds only ciphertext and cannot read task or event contents
- **Android App, Home Screen Widgets & Notifications**
  - Native Jetpack Glance widgets for Month overview and Task checklist
  - Local notifications for upcoming gaps and scheduled tasks
- **Additional Quality-of-Life Features**
  - Weekly gap utilization review, timetable bulk entry, task search, quick-add favorites, undo deletion, light/dark color themes, and `--json` output on all CLI commands

---

## Quick Start

### Prerequisites

- **Rust** 1.89+ (Edition 2024)
- **Node.js 22** & **pnpm** (for the GUI and sync server)
- On Linux desktop builds, Tauri 2 system dependencies (WebKitGTK 4.1, GTK 3, libsoup 3, etc.)

If you use Nix, all required toolchains and libraries are provided by the flake:

```bash
nix develop
```

### Run the CLI

```bash
cargo run -p sukima-cli -- today
cargo run -p sukima-cli -- task add "Review flashcards" -m 15 --place anywhere --energy low
cargo run -p sukima-cli -- event add "Meeting" 13:00 14:00
cargo run -p sukima-cli -- gaps
cargo run -p sukima-cli -- next
```

All commands accept `--json`. Run `cargo run -p sukima-cli -- --help` for the full command list.

### Run or Build the Desktop GUI

```bash
cd apps/app
pnpm install
cargo tauri dev             # Development mode
cargo tauri build           # Release build (use --no-bundle for binary only)
```

---

## Self-Hosting & External Integrations (Optional)

1. **Multi-Device E2E Sync Server (Cloudflare Worker + D1)**
   - Guide (Japanese): [server/README.md](server/README.md)
   - Deploy `server/` to your own Cloudflare account, create a D1 database, set `SYNC_TOKEN` as a Worker secret, and connect your devices with the server URL, token, and your passphrase.
2. **Google Calendar Integration**
   - Guide (Japanese): [docs/google-setup.md](docs/google-setup.md)
   - Create a Desktop OAuth client in your own Google Cloud project with Google Calendar API enabled.
3. **Android Build, Signing & Google Calendar on Android**
   - Guide (Japanese): [docs/android.md](docs/android.md)
   - Google Cloud binds Android OAuth clients globally to `(package_name, signing_key_SHA-1)`. To use Google Calendar on Android with your own OAuth client, generate your own release keystore and build/sign the APK yourself (e.g., by forking this repository and setting `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` in GitHub Actions secrets).

---

## Repository Structure

```text
sukima/
├── crates/
│   ├── sukima-core/      # Domain model, gap detection, rule-based suggester, HLC (pure, no I/O)
│   ├── sukima-store/     # SQLite (rusqlite bundled), schema migrations, repository
│   ├── sukima-calendar/  # Google Calendar API client, OAuth, two-way sync
│   ├── sukima-sync/      # Argon2id / XChaCha20-Poly1305 encryption & sync engine
│   ├── sukima-suggest/   # Extension crate for custom Suggester implementations
│   └── sukima-cli/       # CLI binary (`sukima`)
├── apps/
│   └── app/              # Tauri 2 app (Svelte 5 + TypeScript; desktop & Android)
├── plugins/
│   └── tauri-plugin-sukima-android/  # Kotlin plugin (Glance widgets, Android Keystore, Google auth, notifications)
├── server/               # Cloudflare Worker + D1 sync server
└── docs/                 # Architecture and setup guides (Japanese)
```

Dependency direction: `cli / app → suggest, store, calendar, sync → core`. `sukima-core` performs no I/O, network access, or wall-clock lookups (`now` is always passed in).

---

## Development & Verification

```bash
# Rust (repository root)
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench -p sukima-core

# Frontend (apps/app)
cd apps/app
pnpm install && pnpm check && pnpm build

# Sync server (server)
cd server
pnpm install && pnpm check && pnpm test

# Android (inside `nix develop .#android`, from apps/app; see docs/android.md)
cargo clippy -p sukima-app -p tauri-plugin-sukima-android --target x86_64-linux-android -- -D warnings
cargo tauri android build --debug --apk --target x86_64
```

---

## Documentation (Japanese)

- [docs/DESIGN.md](docs/DESIGN.md) — Architecture, domain model, encryption, and sync design
- [server/README.md](server/README.md) — Deploying the Cloudflare Worker + D1 sync server
- [docs/google-setup.md](docs/google-setup.md) — Setting up Google Calendar OAuth
- [docs/android.md](docs/android.md) — Signing, building, and installing the Android app

---

## License

Dual-licensed under either of:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
