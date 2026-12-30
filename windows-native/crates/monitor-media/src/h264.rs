//! Independent read-only camera tap for H.264. Never changes the recording profile.
use super::*;
use anyhow::ensure;
use windows::Storage::Streams::Buffer;

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;
pub const NV12_SIZE: usize = WIDTH as usize * HEIGHT as usize * 3 / 2;

pub fn ffmpeg() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("no executable directory")?;
    let path = dir.join("ffmpeg.exe");
    #[cfg(debug_assertions)]
    if !path.is_file() && dir.ends_with("deps") {
        return Ok(dir
            .parent()
            .context("no debug directory")?
            .join("ffmpeg.exe"));
    }
    ensure!(
        path.is_file(),
        "ffmpeg.exe missing beside CameraMonitor.exe"
    );
    Ok(path)
}

pub fn capture(camera_id: String, mut send: impl FnMut(Vec<u8>) -> bool) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
    let result = (|| -> Result<()> {
        let mut timer = PreviewTimerResolution::default();
        timer.set_active(true);
        let mut active = create_shared_preview_reader(
            (!camera_id.is_empty()).then_some(camera_id.as_str()),
            (WIDTH, HEIGHT),
            "NV12",
        )?;
        ensure!(
            active.reader.StartAsync()?.join()? == MediaFrameReaderStartStatus::Success,
            "NV12 camera start failed"
        );
        active.started = true;
        let result = (|| -> Result<()> {
            let buffer = Buffer::Create(NV12_SIZE as u32)?;
            let mut last = Instant::now();
            let mut due = last;
            let interval = Duration::from_secs_f64(1. / 30.);
            loop {
                let now = Instant::now();
                if now < due {
                    thread::sleep(due - now);
                }
                let frame = match active.reader.TryAcquireLatestFrame() {
                    Ok(f) => f,
                    Err(e) if e.code().is_ok() => {
                        ensure!(
                            last.elapsed() < Duration::from_secs(4),
                            "no new camera frames"
                        );
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                last = Instant::now();
                due = (due + interval).max(last);
                let bitmap = frame.VideoMediaFrame()?.SoftwareBitmap()?;
                ensure!(
                    bitmap.PixelWidth()? == WIDTH as i32
                        && bitmap.PixelHeight()? == HEIGHT as i32
                        && bitmap.BitmapPixelFormat()? == BitmapPixelFormat::Nv12,
                    "unexpected preview format"
                );
                bitmap.CopyToBuffer(&buffer)?;
                bitmap.Close()?;
                frame.Close()?;
                ensure!(
                    buffer.Length()? as usize == NV12_SIZE,
                    "invalid NV12 buffer length"
                );
                let mut data = vec![0; NV12_SIZE];
                DataReader::FromBuffer(&buffer)?.ReadBytes(&mut data)?;
                if !send(data) {
                    break;
                }
            }
            Ok(())
        })();
        stop_preview_reader(&mut Some(active));
        result
    })();
    unsafe { CoUninitialize() };
    result
}
