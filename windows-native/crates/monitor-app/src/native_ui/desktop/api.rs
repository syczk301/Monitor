use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use futures_util::StreamExt;
use gpui::RenderImage;
use monitor_storage::Settings;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, runtime::Handle, sync::watch, task::JoinHandle};
use tower::ServiceExt;

#[derive(Clone)]
pub struct Api {
    pub local: Option<(
        monitor_web::PreviewHub,
        Arc<RwLock<monitor_media::RuntimeStatus>>,
    )>,
    pub handle: Handle,
    pub routes: Router,
    pub settings: Arc<RwLock<Settings>>,
}

pub struct Worker(pub JoinHandle<()>);
impl Drop for Worker {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(debug_assertions)]
pub static OUTPUT_SAMPLES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(debug_assertions)]
pub static AUDIO_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub type Frame = Arc<RenderImage>;

impl Api {
    // Only data and media routes are dispatched in process, without opening a socket.
    async fn body(&self, verb: &str, uri: &str, payload: Value) -> Result<Body> {
        let request = Request::builder()
            .method(verb)
            .uri(uri)
            .header("Content-Type", "application/json")
            .body(if payload.is_null() {
                Body::empty()
            } else {
                Body::from(serde_json::to_vec(&payload)?)
            })?;
        let response = tokio::time::timeout(
            Duration::from_secs(90),
            self.routes.clone().oneshot(request),
        )
        .await??;
        let code = response.status();
        if !code.is_success() {
            let data = to_bytes(response.into_body(), 65536).await?;
            let message = serde_json::from_slice::<Value>(&data)
                .ok()
                .and_then(|v| v["detail"].as_str().map(str::to_owned))
                .unwrap_or_else(|| String::from_utf8_lossy(&data).into_owned());
            anyhow::bail!("{code}  {message}");
        }
        Ok(response.into_body())
    }

    pub async fn request(&self, verb: &str, uri: &str, data: Value) -> Result<Value> {
        let body = self.body(verb, uri, data).await?;
        Ok(serde_json::from_slice(
            &to_bytes(body, 64 * 1024 * 1024).await?,
        )?)
    }
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request("GET", path, Value::Null).await
    }

    pub async fn video(&self, path: &str, output: watch::Sender<Option<Frame>>) -> Result<()> {
        let mut stream = self
            .body("GET", path, Value::Null)
            .await?
            .into_data_stream();
        let mut pending = vec![];
        while let Some(chunk) = tokio::time::timeout(Duration::from_secs(12), stream.next()).await?
        {
            pending.extend_from_slice(&chunk?);
            while let Some(jpeg) = monitor_web::take_mjpeg_frame(&mut pending)? {
                let frame = tokio::task::spawn_blocking(move || super::decode(&jpeg)).await??;
                output.send_replace(Some(frame));
            }
        }
        anyhow::bail!("视频流已断开")
    }

    pub async fn audio(&self, path: &str) -> Result<()> {
        let mut stream = self
            .body("GET", path, Value::Null)
            .await?
            .into_data_stream();
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<f32>>(10);
        let mut output = tokio::task::spawn_blocking(move || -> Result<()> {
            let mut device = rodio::OutputStreamBuilder::open_default_stream()?;
            device.log_on_drop(false);
            let sink = rodio::Sink::connect_new(device.mixer());
            while let Some(samples) = rx.blocking_recv() {
                if sink.len() < 10 {
                    let source = rodio::buffer::SamplesBuffer::new(1, 16000, samples);
                    #[cfg(debug_assertions)]
                    let source =
                        rodio::Source::periodic_access(source, Duration::from_secs(60), |source| {
                            OUTPUT_SAMPLES.fetch_add(
                                source.size_hint().0,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                        });
                    sink.append(source);
                }
            }
            Ok(())
        });
        let mut pcm = Vec::new();
        loop {
            tokio::select! {
                done = &mut output => return done?,
                packet = tokio::time::timeout(Duration::from_secs(10),stream.next()) => {
                    pcm.extend_from_slice(&packet?.context("音频流已断开")??);
                    // TCP reads can be partial or combine many WASAPI packets. Queue
                    // fixed 40 ms blocks to absorb jitter with bounded playback latency.
                    const BLOCK:usize=16000*2*40/1000;
                    for block in pcm.chunks_exact(BLOCK) {
                        #[cfg(debug_assertions)]
                        AUDIO_PEAK.fetch_max(block.chunks_exact(2).map(|s|i16::from_le_bytes([s[0],s[1]]).unsigned_abs() as usize).max().unwrap_or(0),std::sync::atomic::Ordering::Relaxed);
                        let samples=block.chunks_exact(2).map(|s| i16::from_le_bytes([s[0],s[1]]) as f32/32768.).collect();
                        let _=tx.try_send(samples);
                    }
                    pcm.drain(..pcm.len()/BLOCK*BLOCK);
                }
            }
        }
    }

    pub async fn copy_clip(&self, id: &str, dest: &Path, expected: u64) -> Result<()> {
        let path = format!(
            "/api/recordings/file?path={}",
            monitor_web::percent_encode_query(id)
        );
        let mut stream = self
            .body("GET", &path, Value::Null)
            .await?
            .into_data_stream();
        let mut file = tokio::fs::File::create(dest).await?;
        let mut bytes = 0u64;
        while let Some(packet) =
            tokio::time::timeout(Duration::from_secs(30), stream.next()).await?
        {
            let packet = packet?;
            bytes += packet.len() as u64;
            ensure!(
                expected == 0 || bytes <= expected,
                "录像大小发生变化，请刷新"
            );
            file.write_all(&packet).await?;
        }
        ensure!(
            bytes > 0 && (expected == 0 || expected == bytes),
            "录像下载不完整"
        );
        file.flush().await?;
        Ok(())
    }

    pub async fn clip(
        &self,
        id: &str,
        expected: u64,
    ) -> Result<(PathBuf, Option<tempfile::TempDir>)> {
        if id.starts_with("remote:") {
            let tmp = tempfile::tempdir()?;
            let path = tmp.path().join("playback.mp4");
            self.copy_clip(id, &path, expected).await?;
            Ok((path, Some(tmp)))
        } else {
            let settings = self.settings.read().unwrap().clone();
            let id = id.to_owned();
            Ok((
                tokio::task::spawn_blocking(move || {
                    monitor_storage::resolve_recording(&settings, &id)
                })
                .await??,
                None,
            ))
        }
    }
}
