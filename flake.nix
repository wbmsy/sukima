{
  description = "sukima development environment";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  # Rust with the Android standard libraries (nixpkgs' rustc has none).
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      # Only the Android shell needs the Android SDK, whose license must be accepted.
      # By running `nix develop .#android`, you accept the Android SDK license terms.
      androidPkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
        config = {
          allowUnfree = true;
          android_sdk.accept_license = true;
        };
      };
      android = androidPkgs.androidenv.composeAndroidPackages {
        platformVersions = [
          "35"
          "36"
          "37"
        ];
        buildToolsVersions = [
          "35.0.0"
          "36.0.0"
        ];
        includeNDK = true;
        ndkVersions = [ "28.2.13676358" ];
        includeEmulator = true;
        includeSystemImages = true;
        systemImageTypes = [ "google_apis_playstore" ];
        abiVersions = [ "x86_64" ];
      };
      androidSdk = "${android.androidsdk}/libexec/android-sdk";
      ndkBin = "${androidSdk}/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin";
      androidRust = androidPkgs.rust-bin.stable.latest.default.override {
        extensions = [
          "rust-src"
          "clippy"
          "rustfmt"
        ];
        targets = [
          "aarch64-linux-android"
          "armv7-linux-androideabi"
          "i686-linux-android"
          "x86_64-linux-android"
        ];
      };
      # Libraries Tauri 2 needs on Linux (WebKitGTK 4.1 and friends).
      tauriLibs = with pkgs; [
        webkitgtk_4_1
        gtk3
        libsoup_3
        glib
        glib-networking
        cairo
        pango
        gdk-pixbuf
        atk
        librsvg
        openssl
        dbus
      ];
    in
    {
      devShells.${system} = {
        default = pkgs.mkShell {
          packages =
            with pkgs;
            [
              cargo
              rustc
              rustfmt
              clippy
              rust-analyzer
              pkg-config
              nodejs_22
              pnpm
              cargo-tauri
              wrangler
            ]
            ++ tauriLibs;
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          # HTTPS inside the WebView, and icons/schemas for GTK.
          GIO_MODULE_DIR = "${pkgs.glib-networking}/lib/gio/modules/";
          XDG_DATA_DIRS = "${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}";
          # WebKitGTK's DMA-BUF renderer shows a blank window under WSLg.
          WEBKIT_DISABLE_DMABUF_RENDERER = "1";
          # Japanese fonts for the WebView (minimal systems such as WSL have none).
          FONTCONFIG_FILE = pkgs.makeFontsConf {
            fontDirectories = with pkgs; [
              noto-fonts-cjk-sans
              noto-fonts
              noto-fonts-color-emoji
            ];
          };
          # The workerd that npm installs does not run on NixOS; Wrangler and the
          # Workers test plugin (server/) use the patched one from nixpkgs instead.
          shellHook = ''
            export MINIFLARE_WORKERD_PATH="$(ls -d ${pkgs.wrangler}/lib/node_modules/.pnpm/@cloudflare+workerd-linux-64@*/node_modules/@cloudflare/workerd-linux-64/bin/workerd | sort -V | tail -1)"
          '';
        };

        # `nix develop .#android`: Tauri's Android build and the emulator.
        android = pkgs.mkShell {
          packages = [
            androidRust
            android.androidsdk
            pkgs.jdk17
            pkgs.nodejs_22
            pkgs.pnpm
            pkgs.cargo-tauri
            pkgs.pkg-config
          ];
          ANDROID_HOME = androidSdk;
          ANDROID_SDK_ROOT = androidSdk;
          NDK_HOME = "${androidSdk}/ndk/28.2.13676358";
          JAVA_HOME = pkgs.jdk17.home;
          # Gradle would otherwise download its own aapt2, which does not run on NixOS.
          GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${androidSdk}/build-tools/36.0.0/aapt2";
          # The NDK compilers for plain cargo (clippy); `cargo tauri android` sets
          # these itself. 26 is the app's minSdk.
          CC_x86_64_linux_android = "${ndkBin}/x86_64-linux-android26-clang";
          AR_x86_64_linux_android = "${ndkBin}/llvm-ar";
          CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = "${ndkBin}/x86_64-linux-android26-clang";
          CC_aarch64_linux_android = "${ndkBin}/aarch64-linux-android26-clang";
          AR_aarch64_linux_android = "${ndkBin}/llvm-ar";
          CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "${ndkBin}/aarch64-linux-android26-clang";
        };
      };
    };
}
