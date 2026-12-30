//! GPUI-only Annex B over the existing authenticated TLS transport.
use super::*;
use monitor_media::h264::{capture, ffmpeg};
use std::{io::Cursor, process::Stdio};
use tokio::{
    process::Command,
    sync::{Semaphore, mpsc},
};

pub const PATH: &str = "/api/live/h264";
const MIME: &str = "video/h264";
// Reserve at most one hardware encoding session for preview. Additional viewers
// use the existing shared JPEG feed, leaving recording resources alone.
static SLOT: Semaphore = Semaphore::const_new(1);
static METRICS: RwLock<(&str, f64)> = RwLock::new(("", 0.));

pub(super) fn status() -> Value {
    let (encoder, fps) = *METRICS.read().unwrap();
    json!({"installed":ffmpeg().is_ok_and(|path|path.is_file()),"active":!encoder.is_empty(),"encoder":encoder,"input_fps":fps,"width":1920,"height":1080,"target_fps":30,"bitrate":560000})
}
struct Session {
    _slot: tokio::sync::SemaphorePermit<'static>,
}
impl Drop for Session {
    fn drop(&mut self) {
        *METRICS.write().unwrap() = ("", 0.);
    }
}

fn encoder(name: &str, direct: bool) -> Result<Command> {
    let mut cmd = Command::new(ffmpeg()?);
    cmd.creation_flags(0x08000000)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if direct {
        cmd.args(monitor_media::uvc::input_args());
    } else {
        cmd.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "nv12",
            "-s",
            "1920x1080",
            "-framerate",
            "30",
            "-i",
            "pipe:0",
        ]);
    }
    cmd.args(["-an", "-c:v", name]);
    match name {
        "h264_nvenc" => cmd.args([
            "-preset",
            "p3",
            "-tune",
            "ull",
            "-rc",
            "cbr",
            "-zerolatency",
            "1",
        ]),
        "h264_qsv" => cmd.args([
            "-async_depth",
            "1",
            "-look_ahead",
            "0",
            "-low_delay_brc",
            "1",
        ]),
        "h264_amf" => cmd.args(["-usage", "ultralowlatency", "-rc", "cbr"]),
        _ => cmd.args([
            "-hw_encoding",
            "1",
            "-rate_control",
            "cbr",
            "-scenario",
            "live_streaming",
        ]),
    };
    cmd.args([
        "-bf",
        "0",
        "-g",
        "30",
        "-b:v",
        "560k",
        "-maxrate",
        "560k",
        "-bufsize",
        "280k",
        "-fps_mode",
        "passthrough",
        "-flush_packets",
        "1",
        "-f",
        "h264",
        "pipe:1",
    ]);
    Ok(cmd)
}

pub(super) async fn stream(State(state): State<WebState>) -> Response {
    match start(state).await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(%error,"hardware video unavailable");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

async fn start(state: WebState) -> Result<Response> {
    let session = Session {
        _slot: SLOT.try_acquire()?,
    };
    let camera = state.settings.read().unwrap().camera_id.clone();
    let id = camera.clone();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(1);
    ffmpeg()?;
    let direct = state.runtime.read().unwrap().capture_backend == monitor_media::uvc::BACKEND;
    let guard = if direct {
        *state.preview.direct.write().unwrap() = Some(tx);
        Some(PreviewGuard::new(state.runtime.clone()))
    } else {
        tokio::task::spawn_blocking(move || {
            if let Err(error) = capture(id, |frame| {
                !matches!(
                    tx.try_send(frame),
                    Err(mpsc::error::TrySendError::Closed(_))
                )
            }) {
                tracing::warn!(%error,"hardware preview capture failed");
                #[cfg(debug_assertions)]
                eprintln!("NV12 capture: {error:#}");
            }
        });
        None
    };
    for name in ["h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"] {
        if direct && name != "h264_nvenc" {
            break;
        }
        let mut child = encoder(name, direct)?.spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        // A backend is available only once it actually emits a bitstream.
        let mut pending = Vec::<u8>::new();
        let first = timeout(Duration::from_secs(4), async {
            let mut buf = vec![0; 16384];
            let feed = async {
                while let Some(frame) = rx.recv().await {
                    pending = frame;
                    while !pending.is_empty() {
                        let n = stdin.write(&pending).await?;
                        anyhow::ensure!(n > 0, "encoder pipe closed");
                        pending.drain(..n);
                    }
                }
                anyhow::bail!("capture stopped")
            };
            tokio::select! {
                read=stdout.read(&mut buf)=>{
                    let n=read?;
                    anyhow::ensure!(n>0,"encoder stopped");
                    buf.truncate(n);
                    Ok::<_,anyhow::Error>(buf)
                }
                result=feed=>result
            }
        })
        .await;
        let Ok(Ok(first)) = first else {
            if rx.is_closed() {
                break;
            }
            continue;
        };
        tracing::info!(name, "1080p hardware preview started");
        #[cfg(debug_assertions)]
        eprintln!("1080p hardware encoder: {name}");
        *METRICS.write().unwrap() = (name, 0.);
        let body = Body::from_stream(stream! {
            let _slot=session;
            let _guard=guard;
            let _encoder=child;
            yield Ok::<_,std::io::Error>(Bytes::from(first));
            let pump=async move{
                if !pending.is_empty() && stdin.write_all(&pending).await.is_err(){return;}
                let mut start=std::time::Instant::now();
                let mut frames=0;

                while let Some(frame)=rx.recv().await{
                    if (state.runtime.read().unwrap().capture_backend==monitor_media::uvc::BACKEND)!=direct || state.settings.read().unwrap().camera_id!=camera || stdin.write_all(&frame).await.is_err(){break;}
                    frames+=1;
                    if start.elapsed().as_secs_f64()>=2.{
                        let fps=frames as f64/start.elapsed().as_secs_f64();
                        METRICS.write().unwrap().1=fps;
                        #[cfg(debug_assertions)]
                        eprintln!("encoder input {fps:.2} fps");
                        start=std::time::Instant::now();
                        frames=0;
                    }
                }
            };
            tokio::pin!(pump);
            let mut buf=[0;16384];
            loop{
                tokio::select!{
                    _=&mut pump=>break,
                    result=timeout(Duration::from_secs(4),stdout.read(&mut buf))=>match result{
                        Ok(Ok(n)) if n>0=>yield Ok(Bytes::copy_from_slice(&buf[..n])),
                        _=>break
                    }
                }
            }
        });
        return Ok((
            [
                (header::CONTENT_TYPE, MIME),
                (header::CACHE_CONTROL, "no-store"),
            ],
            body,
        )
            .into_response());
    }
    anyhow::bail!("no usable hardware H.264 encoder")
}

pub async fn open(node: &RemoteNode) -> Result<impl AsyncRead + Unpin + Send + use<>> {
    let (socket, initial, status, kind) = open_remote_response(node, "GET", PATH, None).await?;
    anyhow::ensure!(
        status == 200 && kind == MIME,
        "H.264 unavailable: HTTP {status}"
    );
    Ok(Cursor::new(initial).chain(socket))
}
