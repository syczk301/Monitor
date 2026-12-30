use super::api::Frame;
use anyhow::{Context, Result};
use monitor_media::h264::{HEIGHT, WIDTH, ffmpeg};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::{Instant, timeout},
};

// Requiring a D3D11 surface at hwdownload prevents a silent software fallback.
pub async fn play(
    node: monitor_storage::RemoteNode,
    output: &watch::Sender<Option<Frame>>,
    active: &watch::Sender<bool>,
) -> Result<()> {
    let exe = ffmpeg()?;
    let mut stream = monitor_web::h264::open(&node).await?;
    let mut child = Command::new(exe)
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-hwaccel",
            "d3d11va",
            "-hwaccel_output_format",
            "d3d11",
            "-flags",
            "low_delay",
            "-probesize",
            "32",
            "-analyzeduration",
            "1",
            "-f",
            "h264",
            "-i",
            "pipe:0",
            "-an",
            "-vf",
            "hwdownload,format=nv12,scale=1920:1080,format=bgra",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-flush_packets",
            "1",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut pixels = child.stdout.take().unwrap();
    let pump = async {
        let mut buf = [0; 16384];
        loop {
            let n = timeout(Duration::from_secs(6), stream.read(&mut buf)).await??;
            anyhow::ensure!(n > 0, "H.264 stream closed");
            input.write_all(&buf[..n]).await?;
        }
    };
    let display = async {
        let mut sampled = 0;
        let mut started = Instant::now();
        let mut due = started;
        loop {
            let mut data = vec![0; WIDTH as usize * HEIGHT as usize * 4];
            timeout(Duration::from_secs(6), pixels.read_exact(&mut data)).await??;
            let rgba =
                image::RgbaImage::from_raw(WIDTH, HEIGHT, data).context("bad H.264 output")?;
            let frame = gpui::RenderImage::new(vec![image::Frame::new(rgba)]);
            // Smooth short bursts without accumulating an unbounded playout delay.
            tokio::time::sleep_until(due).await;
            due = (due + Duration::from_secs_f64(1. / 30.))
                .max(Instant::now() + Duration::from_millis(12));
            if !*active.borrow() {
                active.send_replace(true);
            }
            output.send_replace(Some(Arc::new(frame)));
            sampled += 1;
            if started.elapsed().as_secs_f64() >= 3. {
                #[cfg(debug_assertions)]
                eprintln!(
                    "D3D11 H.264 1920x1080 decoded {:.2} fps",
                    sampled as f64 / started.elapsed().as_secs_f64()
                );
                tracing::debug!(sampled, "H.264 decoded frames");
                sampled = 0;
                started = Instant::now();
            }
        }
    };
    tokio::select! {r=pump=>r,r=display=>r}
}
