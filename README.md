# Camera Monitor

Camera Monitor is a native Windows monitoring and continuous-recording application written in Rust. The production runtime is a single `CameraMonitor.exe` and does not start Python, OpenCV, FFmpeg, Node, .NET, or an AI model.

The companion Android app provides live video, audio and recording access, with embedded ZeroTier and Tailscale connections.

## Download — Windows 4.9.7 / Android 1.0.1

See the [Windows 4.9.7 release](https://github.com/syczk301/Monitor/releases/tag/4.9.7) and the [Android 1.0.1 release](https://github.com/syczk301/Monitor/releases/tag/1.0.1).

| Platform | Download | Update from an installed version |
| --- | --- | --- |
| Windows x64 | [MSI installer](https://github.com/syczk301/Monitor/releases/download/4.9.7/CameraMonitor-4.9.7-x64.msi) | Tray menu → Check for updates |
| Android | [APK](https://github.com/syczk301/Monitor/releases/download/1.0.1/monitor-android-1.0.1-release.apk) | Settings → Check for updates |

Android **1.0.1** uses the phone’s connected Tailscale VPN for paired computers. Keep Tailscale DNS enabled. Install over 1.0.0 to preserve pairing. Users of the previous 4.x series should download and install the APK manually. See the [Android setup notes](android-app/README.md).

Version 4.9.7 learns the computer's ZeroTier and Tailscale server addresses and selects the matching address when switching networks. Upgrade both clients, then connect through one working address to learn the other route. See [setup and manual override](android-app/docs/adaptive-network-addresses.md).

## Repository layout

- `windows-native/` — Rust workspace, embedded web interface, tray resources, MSI source, and release artifacts.
- `android-app/` — Android client source.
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
