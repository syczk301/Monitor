//! Opt-in, debug-only diagnostics. No tray registration, listener or saved setting changes.
use super::super::{
    api::{AUDIO_PEAK, Api, OUTPUT_SAMPLES},
    open_panel,
    player::Command,
};
use super::{Page, list, text};
use anyhow::{Result, ensure};
use gpui::{Application, Timer};
use monitor_media::MediaService;
use monitor_storage::{AppPaths, RecordingMode, Repository, Settings};
use monitor_web::{AudioHub, PreviewHub, RemotePreviewHub, WebState};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, RwLock, atomic::Ordering},
    time::{Duration, Instant},
};

pub(crate) fn hardware_check() -> Result<()> {
    let mut paths = AppPaths::discover()?;
    let mut config: Settings = serde_json::from_slice(&std::fs::read(&paths.settings)?)?;
    let dir = tempfile::tempdir()?;
    paths.settings = dir.path().join("settings.json");
    paths.database = dir.path().join("monitor.db");
    config.recording_mode = RecordingMode::Off;
    let mut disabled = config.clone();
    // MediaService normally recovers partial segments at startup. Isolate that step.
    disabled.recording_root = dir.path().join("capture");
    let preview = PreviewHub::new();
    let video = preview.clone();
    let audio = AudioHub::new();
    let pcm = audio.clone();
    let mut media = MediaService::start(
        disabled,
        Some(Arc::new(move |bytes| video.publish_frame(bytes))),
        if cfg!(test) {
            None
        } else {
            Some(Arc::new(move |bytes| pcm.publish(bytes)))
        },
    )?;
    let status = media.status();
    let settings = Arc::new(RwLock::new(config));
    let rt = tokio::runtime::Runtime::new()?;
    let state = WebState {
        settings: settings.clone(),
        paths: paths.clone(),
        repository: Repository::open(paths.database.clone())?,
        runtime: status.clone(),
        media: media.controller(),
        preview: preview.clone(),
        remote_preview: RemotePreviewHub::default(),
        audio,
    };
    #[cfg(test)]
    let _stop = rt.block_on(loopback(state.clone(), dir.path()))?;
    let api = Api {
        local:Some((preview.clone(),status.clone())),
        handle: rt.handle().clone(),
        settings: settings.clone(),
        routes: monitor_web::router(state),
    };
    // Exercise the real camera encoder through the compact HTTP handler alongside
    // the native preview. Limit the reader to the observed slow-link video budget.
    let routes = api.routes.clone();
    let probe = rt.spawn(async move {
        use axum::{body::Body, http::Request};
        use futures_util::StreamExt;
        use tower::ServiceExt;
        let request = Request::get("/stream").header("X-Monitor-Profile", "compact-v1").body(Body::empty())?;
        let mut stream = routes.oneshot(request).await?.into_body().into_data_stream();
        let mut frames = 0;
        let mut bytes = 0;
        let mut pending = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6) {
            let packet = tokio::time::timeout(Duration::from_secs(2), stream.next()).await?.ok_or_else(|| anyhow::anyhow!("compact preview closed"))??;
            bytes += packet.len();
            tokio::time::sleep(Duration::from_secs_f64(packet.len() as f64 / (103. * 1024.))).await;
            pending.extend_from_slice(&packet);
            while let Some(jpeg) = monitor_web::take_mjpeg_frame(&mut pending)? {
                super::super::decode(&jpeg)?;
                frames += 1;
            }
        }
        let secs = start.elapsed().as_secs_f64();
        eprintln!(
            "compact local camera, simulated 103 KiB/s: {frames} frames, {:.1} fps, {:.1} KiB/s, {} bytes/frame",
            frames as f64 / secs,
            bytes as f64 / 1024. / secs,
            bytes / frames.max(1)
        );
        ensure!(frames > 5, "compact preview failed");
        Ok::<(), anyhow::Error>(())
    });
    let passed = Rc::new(Cell::new(0u8));
    let result = passed.clone();
    Application::new().with_assets(super::super::design::Assets).run(move |cx| {
        let panel = open_panel(cx, preview, status.clone(), "硬件测试".into(), api).unwrap();
        cx.spawn(async move |cx| {
            let mut step = 0;
            let mut since = Instant::now();
            let mut count = 0;
            let mut previous = None;
            let mut audio = false;
            let mut first_frame = None;
            let mut seeked = false;
            loop {
                Timer::after(Duration::from_millis(12)).await;
                let elapsed = since.elapsed().as_secs_f64();
                let advance = panel
                    .update(cx, |p, cx| {
                        let d = &p.workspace.data;
                        let current = if step == 0 { p.frame.as_ref() } else { d.image.as_ref() };
                        if let Some(image) = current
                            && previous != Some(image.id)
                        {
                            previous = Some(image.id);
                            count += 1;
                            first_frame.get_or_insert(elapsed);
                        }
                        match step {
                            0 if elapsed >= 7.0 => {
                                let s = status.read().unwrap().clone();
                                eprintln!(
                                    "local window update rate: {:.1} fps, first frame {:.2}s",
                                    (count as f64 - 1.) / (elapsed - first_frame.unwrap_or(0.)).max(0.1),
                                    first_frame.unwrap_or(-1.)
                                );
                                eprintln!(
                                    "local: {} frames/{}s, {}x{}, preview {:.1} fps, {} {}",
                                    count, elapsed, s.width, s.height, s.preview_fps, s.last_error, s.preview_error
                                );
                                if count > 5 {
                                    result.set(result.get() | 1);
                                }
                                p.select(Page::Monitor, cx);
                            }
                            1 if !d.busy || elapsed > 25. => {
                                eprintln!("camera enumeration: {} devices, {}", list(&d.cameras["cameras"]).len(), d.error);
                                if let Some(remote) = list(&d.cameras["cameras"]).iter().find(|c| c["online"] == true && c["source"] == "remote") {
                                    // Select the already active remote camera in memory only.
                                    settings.write().unwrap().selected_camera_key = text(&remote["id"]).to_owned();
                                    p.select(Page::Monitor, cx);
                                } else {
                                    p.select(Page::Recordings, cx);
                                    step = 2;
                                }
                            }
                            2 => {
                                if !audio && d.audio_url.starts_with("/api/remote_audio/") {
                                    audio = true;
                                    first_frame=None;count=0;
                                    since = Instant::now();
                                    p.sound();
                                    return false;
                                }
                                if elapsed < if *d.hardware.borrow(){45.}else{16.} {
                                    return false;
                                }
                                eprintln!("hardware H.264 {}, window {:.2} fps, steady {:.2} fps, first {:.2}s", *d.hardware.borrow(),d.displayed.2,(count as f64-1.)/(elapsed-first_frame.unwrap_or(0.)).max(0.01),first_frame.unwrap_or(-1.));
                                let samples = OUTPUT_SAMPLES.load(Ordering::Relaxed);
                                let peak = AUDIO_PEAK.load(Ordering::Relaxed);
                                let local = status.read().unwrap();
                                eprintln!("after switching: local viewers {}, capture {}", local.preview_clients, local.capture_status);
                                eprintln!("remote: {count} frames/{elapsed:.1}s, samples started {samples}, peak {peak}, {}", d.error);
                                drop(local);
                                if count > 5 && (!cfg!(test) || (*d.hardware.borrow() && count>1000)) && d.stream.starts_with("/api/remote_stream/") {
                                    result.set(result.get() | 2);
                                }
                                if samples > 16000 && peak > 0 {
                                    result.set(result.get() | 4);
                                }
                                p.select(Page::Recordings, cx);
                            }
                            3 if !d.busy || elapsed > 40. => {
                                let entries = list(&d.clips).iter().flat_map(|g| list(&g["items"])).collect::<Vec<_>>();
                                let remote = entries.iter().filter(|c| text(&c["device_id"]).starts_with("remote:")).count();
                                eprintln!("recordings: {} total, {remote} remote, {}", entries.len(), d.error);
                                let clip = entries
                                    .iter()
                                    .find(|c| text(&c["relative_path"]).starts_with("active:") && c["size_bytes"].as_u64().unwrap_or_default() > 10_000_000);
                                if let Some(clip) = clip {
                                    p.play_clip((*clip).clone(), cx);
                                } else {
                                    step = 4;
                                }
                            }
                            4 => {
                                if let Some(player) = &d.player {
                                    let progress = player.progress.borrow().clone();
                                    if progress.seconds > 1. && !seeked {
                                        seeked = true;
                                        let _ = player.commands.send(Command::Seek(progress.duration / 2.));
                                    }
                                    if seeked && progress.seconds >= progress.duration / 2. + 1. && count > 5 {
                                        eprintln!("playback: {count} frames, position {:.1}s / {:.1}s after seek", progress.seconds, progress.duration);
                                        result.set(result.get() | 8);
                                        return true;
                                    }
                                }
                                if elapsed < 22. && d.error.is_empty() {
                                    return false;
                                }
                                eprintln!("playback failed: {count} frames, {}", d.error);
                            }
                            _ => return false,
                        }
                        true
                    })
                    .unwrap();
                if advance {
                    if step >= 4 {
                        break;
                    }
                    step += 1;
                    count = 0;
                    previous = None;
                    first_frame = None;
                    since = Instant::now();
                }
            }
            let _ = panel.update(cx, |p, cx| p.workspace.data.stop(cx));
            cx.update(|cx| cx.quit()).unwrap();
        })
        .detach();
    });
    media.shutdown();
    rt.block_on(probe)??;
    eprintln!(
        "hardware result: {:04b} (playback/audio/remote/local)",
        passed.get()
    );
    ensure!(passed.get() == 15, "hardware check incomplete");
    Ok(())
}

#[cfg(test)]
#[test]
#[ignore = "interactive GPUI, local camera, configured TLS and recording required"]
fn compact_loopback() -> Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    hardware_check()
}

// Keep both ends on loopback. Delay the TLS handshake and throttle downstream
// traffic to exercise negotiation, framing, audio decoding and GPUI rendering.
#[cfg(test)]
async fn loopback(
    mut server: WebState,
    dir: &std::path::Path,
) -> Result<tokio::sync::watch::Sender<bool>> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };
    let proxy = TcpListener::bind("127.0.0.1:0").await?;
    let address = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let mut config = server.settings.read().unwrap().clone();
    config.bind_address = address.to_string();
    config.remote_nodes.clear();
    config.recording_root = dir.join("capture");
    server.settings.write().unwrap().remote_nodes = vec![monitor_storage::RemoteNode {
        address: format!("https://{}", proxy.local_addr()?),
        name: "loopback".into(),
    }];
    server.settings = Arc::new(RwLock::new(config));
    let audio = server.audio.clone();
    tokio::spawn(async move {
        // Quiet 400 Hz synthetic signal prevents microphone feedback.
        let block: Vec<u8> = (0..320)
            .flat_map(|i| {
                ((80. * (i as f64 * std::f64::consts::TAU / 40.).sin()) as i16).to_le_bytes()
            })
            .collect();
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        loop {
            tick.tick().await;
            audio.publish(block.clone());
        }
    });
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        if let Err(error) = monitor_web::serve(server, rx).await {
            eprintln!("loopback: {error:#}");
        }
    });
    tokio::spawn(async move {
        while let Ok((client, _)) = proxy.accept().await {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                let upstream = TcpStream::connect(address).await?;
                let (mut request, mut downstream) = client.into_split();
                let (mut response, mut writer) = upstream.into_split();
                let transfer = async {
                    let mut buf = [0; 8192];
                    loop {
                        let n = response.read(&mut buf).await?;
                        if n == 0 {
                            break;
                        }
                        tokio::time::sleep(Duration::from_secs_f64(n as f64 / (103. * 1024.)))
                            .await;
                        downstream.write_all(&buf[..n]).await?;
                    }
                    Ok::<(), std::io::Error>(())
                };
                tokio::select! {
                    result=transfer =>result,
                    result=tokio::io::copy(&mut request,&mut writer)=>result.map(|_|()),
                }
            });
        }
    });
    Ok(tx)
}
