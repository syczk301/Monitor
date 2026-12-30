# Camera Monitor Native

Both Windows PCs use the same Rust + GPUI application. Each PC can serve
its own camera over HTTPS and view another PC. Windows Media Capture records
locally. Live H.264 hardware encoding and decoding use the packaged FFmpeg
helper. The embedded web dashboard remains available to browsers and phones.

## Development

```powershell
cargo test --workspace
cargo run -p monitor-app
```

Runtime data is stored below `%LOCALAPPDATA%\CameraMonitor`; recordings default
to `F:\monitor`.

For an isolated development launch, `CAMERA_MONITOR_BIND`,
`CAMERA_MONITOR_MODE`, and `CAMERA_MONITOR_RECORDING_ROOT` override the saved
settings for that process without rewriting the user's configuration.

## GPUI desktop

Exit any running Camera Monitor instance first. The desktop build uses the same
camera, settings, recordings, and HTTPS server as the tray build.

```powershell
cargo run -p monitor-app --features desktop
```

The adaptive left sidebar uses embedded [Lucide](https://lucide.dev/) SVGs from lucide-static 0.468.0. See [the icon license](assets/lucide/LICENSE). All six pages use GPUI, with native text fields from gpui-component. The desktop
dispatches JSON and media requests to the shared Rust service in process.
The HTTPS listener continues serving browsers, phones and remote peers.
Windows MediaPlayer supplies synchronized audio and Direct3D video frames for
GPUI playback. Local files open directly. Remote recordings download to a
temporary directory before playback. Closing the player releases the file.

| Tab | Features |
| --- | --- |
| 本机预览 | Local video, diagnostics, fullscreen, session-only recording controls |
| 监控台 | Local and remote cameras, live audio, activity and recording controls |
| 历史记录 | Visits, notes, bulk actions, daily and weekly reports |
| 录像回放 | Device filter, playback and downloads |
| 设备管理 | Camera settings, saved local recording mode and schedule, remote computers |
| 系统设置 | Server addresses, recording folder, status, startup and updates |

Closing hides the panel. Double-click the tray icon to restore it or use the
tray exit command to stop the service. Minimizing or hiding releases the
desktop preview and stops recording playback. Restoring resumes live video. Save edits before switching tabs. Network addresses
come from Windows adapters. Android VPN engines and APK updates remain mobile-only.

Pass `--tray-only` to the desktop executable for the original tray behavior.
Use `--no-default-features` to build a service without GPUI.

Run the window test on an interactive Windows desktop with synthetic JPEG
frames and an in-process fixture. Optionally set `MONITOR_TEST_MP4` to the path
of a nonblank test MP4 longer than four seconds to exercise decoding and seeking.

```powershell
cargo test -p monitor-app --features desktop panel_smoke -- --ignored --nocapture
```

For an interactive hardware check, use the debug build with an available local
camera, a configured online remote camera and a local recording over 10 MB.
This opens the camera, plays live remote audio at the current system volume
and seeks through an existing recording. The check uses temporary settings
and a temporary database, disables recording and skips tray and HTTPS startup.

```powershell
cargo build -p monitor-app --features desktop
$check = Start-Process -FilePath .\target\debug\CameraMonitor.exe -ArgumentList '--hardware-check' -Wait -PassThru -RedirectStandardError "$env:TEMP\CameraMonitor-check.log"
Get-Content "$env:TEMP\CameraMonitor-check.log"
$check.ExitCode
```

The four result bits represent playback, nonzero audio, remote video and
local video in that order. A complete pass prints `1111` and exits with code 0.

## Hardware H.264 preview in GPUI

Build one Windows x64 package for both computers. Supply a trusted FFmpeg
executable with NVENC, QSV, AMF or hardware Media Foundation encoding and
D3D11VA decoding. Extract `target/CameraMonitor-Rust-GPUI-Layout.zip` on both PCs,
keeping `ffmpeg.exe` beside `CameraMonitor.exe`. Each computer keeps its own
settings, recordings and TLS credentials. The hardware codec uses pipes.

```powershell
./scripts/Build-H264.ps1 -FFmpeg C:\tools\ffmpeg.exe
```

The viewer tries `/api/live/h264` over the existing TLS connection. The standard path uses a shared NV12 reader. Native GPUI preview receives BGRA frames independently of the lower resolution browser JPEG profile.

For the tested USB 5843:A582 video-only source, a 1920×1080 recording profile enables Windows Kernel Streaming negotiation for 3840×2160 MJPEG at 30 FPS. One camera pin supplies GPUI, the scheduled recorder and the on-demand remote encoder. The sidecar requires CUDA, mjpeg_cuvid and h264_nvenc. MP4s on this path contain video only. The separate WASAPI stream still supplies remote audio. Other devices and unsupported modes use MediaCapture. The source and displayed frame rates in `/api/health` are independent of the 30 FPS output time base. Slower sensors require repeated frames for CFR.
The 560 kbit/s target favors motion continuity on narrow links. High motion
or noise can reduce visible detail. Source frame rate, network capacity and
GPU availability can limit the achieved rate. Check `/api/health` under
`h264` for encoder and input FPS. The monitor tab reports displayed FPS.
Only one hardware preview session is admitted at a time. Older nodes,
unavailable codecs and extra viewers fall back to MJPEG.

## UVC recording with AAC

The direct 4K UVC path for VID 5843 / PID A582 records 1080p30 H.264 with the configured NVENC bitrate and mono AAC-LC at 48 kHz (96 kb/s target). Recording opens the matching USB capture endpoint in WASAPI shared mode. It does not depend on an open preview or live audio listener. If that endpoint is unavailable, the recorder inserts silence and retries the microphone every two seconds. Windows default audio settings are unchanged.

Both inputs use the Windows performance counter. The recorder repeats the previous JPEG in missing 30 fps slots and aligns PCM packets with WASAPI timestamps. Use an FFmpeg build with CUDA MJPEG decoding, NVENC, native AAC and the MP4 muxer's `hybrid_fragmented` option. This keeps fragments during capture and writes a full seek index on close.

The ignored `usb_aac_segment` test reads `MONITOR_TEST_JPEG` and records six seconds from the physical USB microphone using a 24 fps test feed. Place FFmpeg next to the test binary. The ignored `aac_playback_and_seek` test plays a local `MONITOR_TEST_MP4` via the desktop player and checks seeking to the middle and the final second.

## Low-bandwidth MJPEG and audio

Install the updated executable on both the camera host and the viewer. The
viewer requests `X-Monitor-Profile: compact-v1` on media connections when
TCP and TLS setup takes at least 80 ms. Older camera hosts ignore this header.
The camera host scales the preview to a maximum edge of 448 pixels and paces
JPEG output toward 94 KiB/s. It sends 16 kHz mono μ-law audio at 16 kB/s.
The viewer converts audio back to PCM before playback. Recording settings
and the normal local preview are independent of this profile.

Place FFmpeg in `target/debug/ffmpeg.exe` before running the test below.
The test requires hardware H.264 playback and checks for more than 1000
displayed frames in 45 seconds. It uses the local camera, a quiet synthetic audio
signal and temporary loopback-only HTTPS sockets. It needs an installed
localhost certificate, the project CA and a local recording. A 150 ms delay
before the TLS handshake and a 103 KiB/s limit per downstream connection
exercise the remote relay and GPUI without connecting to another computer.

```powershell
cargo test -p monitor-app --features desktop compact_loopback -- --ignored --nocapture
```
