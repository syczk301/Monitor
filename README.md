# Camera Monitor

Camera Monitor is a native Windows monitoring and continuous-recording application written in Rust. Both PCs use the same [Rust + GPUI package](windows-native/README.md#hardware-h264-preview-in-gpui). The desktop client can stream and view cameras. It uses a bundled FFmpeg helper for hardware H.264 preview.

The companion Android app provides live video, audio and recording access, with embedded ZeroTier and Tailscale connections.

## Download — Windows 1.0.1 and Android 1.0.2

[Android release notes and SHA-256](https://github.com/syczk301/Monitor/releases/tag/1.0.2) · [Windows release notes and SHA-256](https://github.com/syczk301/Monitor/releases/tag/1.0.1)

| Platform | Download | Installation |
| --- | --- | --- |
| Windows x64 | [Complete ZIP](https://github.com/syczk301/Monitor/releases/download/1.0.1/CameraMonitor-1.0.1-Windows-x64.zip) | Exit the tray app and extract the complete folder. Run CameraMonitor.exe. |
| Android | [APK](https://github.com/syczk301/Monitor/releases/download/1.0.2/monitor-android-1.0.2-release.apk) | Settings → Check for updates |

Windows **1.0.1** records AAC from the matching USB microphone on the direct 4K UVC path, even when live monitoring is muted. See [recording details](windows-native/README.md#uvc-recording-with-aac). The standalone EXE only updates existing GPUI installations with compatible supporting files.

Android **1.0.2** prefers the phone’s active Tailscale VPN even on Wi-Fi. Enable adaptive networking and Tailscale DNS. Install over the previous version to preserve pairing. For a new installation, connect to the computer over HTTPS first to learn its Tailscale endpoint. Users of the previous 4.x series should download and install the APK manually. See the [Android setup notes](android-app/README.md).

Version 4.9.7 learns the computer's ZeroTier and Tailscale server addresses and selects the matching address when switching networks. Upgrade both clients, then connect through one working address to learn the other route. See [setup and manual override](android-app/docs/adaptive-network-addresses.md).

## Repository layout

- `windows-native/` — Rust workspace, embedded web interface, tray resources, MSI source, and release artifacts.
- `windows-native/dist/` — locally packaged Windows downloads. The folder may be empty on a fresh checkout.
- `windows-native/target/rust-gpui-layout/` — local desktop deployment used by the running camera service. Keep this directory when clearing compiler caches. A full `cargo clean` also removes the deployment and the model cache in `target/ai/`.
- `android-app/` — Android client source.
- `android-app/dist/` — packaged Android builds and checksums.
- `docs/` — release notes, external access instructions and [Android design checks](docs/android-design-qa-4.6.1.md). Windows-specific references include the [ZeroTier HTTPS guide](windows-native/docs/HTTPS-ZEROTIER.md).
- `.test-runs/` — local test fixtures, Android toolchains and offline dependencies. Dated `archive-*` directories hold earlier test results, screenshots and diagnostics.
- `scripts/` — Caddy and Tailscale external-access helpers.
- `data/monitor.db` — retained only for one-time migration of historical data.
- `Caddyfile` — authenticated reverse proxy from port 8080 to the native service on port 8000.

## Version control

Development continues on `main`. Formal releases use immutable version tags
and GitHub Releases; a permanent branch is not
created for each version. Short-lived feature branches can be merged into
`main` and deleted after their changes are retained there.

Earlier version branch snapshots are retained by existing version tags or
`archive/<old-branch-name>` tags. Archive tags preserve historical code and
do not represent new published releases.

Unified releases publish Windows and Android together at the same version. Android-only fixes keep the Windows Latest release unchanged. See [release packaging rules](docs/releases.md) for required assets and compatibility with older clients. The unified 4.9.6 release uses `v4.9.6`, preserving the existing Android-only `4.9.6` tag and its download links. Subsequent releases use numeric `X.Y.Z` tags.

## Build and test

```powershell
cd windows-native
cargo test --workspace
cargo build --release -p monitor-app
```

The native service listens on `127.0.0.1:8000`. Runtime settings, logs, and the active SQLite database are stored under `%LOCALAPPDATA%\CameraMonitor`; recordings default to `F:\monitor`.

For an isolated development launch, `CAMERA_MONITOR_BIND`, `CAMERA_MONITOR_MODE`, and `CAMERA_MONITOR_RECORDING_ROOT` override settings for that process without rewriting the saved configuration.
