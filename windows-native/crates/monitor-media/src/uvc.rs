use super::*;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
};

pub const BACKEND: &str = "UVC MJPEG / NVDEC";
pub struct Session {
    camera: ks::Camera,
    record: Option<Recording>,
    status: Arc<RwLock<RuntimeStatus>>,
    since: Instant,
    frames: u32,
    last_frame: Instant,
    last_preview: Instant,
    last_user: Instant,
}

// The MJPEG pipe has no sensor timestamps. CUVID otherwise clocks every
// input at exactly 1/30s, shortening recordings on slower cameras. Set time
// before CFR conversion so repeats stay on GPU and never affect source FPS.
pub fn input_args() -> [&'static str; 22] {
    [
        "-hwaccel",
        "cuda",
        "-hwaccel_output_format",
        "cuda",
        "-c:v",
        "mjpeg_cuvid",
        "-resize",
        "1920x1080",
        "-surfaces",
        "6",
        "-probesize",
        "32768",
        "-analyzeduration",
        "1",
        "-f",
        "mjpeg",
        "-framerate",
        "30",
        "-i",
        "pipe:0",
        "-vf",
        "settb=AVTB,setpts=RTCTIME-RTCSTART,fps=30",
    ]
}

fn frame_slot(origin: u64, now: u64) -> u64 {
    (now.saturating_sub(origin) * 30 + 5_000_000) / 10_000_000
}

struct Recording {
    child: Child,
    audio: recording_audio::Track,
    origin: u64,
    written: u64,
    previous: Vec<u8>,
    partial: PathBuf,
    final_path: PathBuf,
    hour: u32,
}
impl Recording {
    fn start(settings: &Settings, hour: u32, status: Arc<RwLock<RuntimeStatus>>) -> Result<Self> {
        fs::create_dir_all(&settings.recording_root)?;
        prune_expired_recordings(&settings.recording_root, settings.retention_days)?;
        reclaim_recording_space(&settings.recording_root, 10 * 1024 * 1024 * 1024)?;
        let (partial, final_path) = next_segment_paths(&settings.recording_root)?;
        let mut cmd = Command::new(h264::ffmpeg()?);
        let (reader, writer) = std::io::pipe()?;
        let origin = recording_audio::clock();
        // CUVID generates sequential timestamps even for variable-rate MJPEG.
        // Supply one frame per QPC slot instead of timestamping after decoding.
        let filter = "settb=1/30,setpts=N";
        let args = input_args();
        cmd.creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(reader))
            .args(["-nostdin", "-loglevel", "error", "-hide_banner", "-n"])
            .args(["-xerror", "-thread_queue_size", "12"])
            .args(&args[..args.len() - 2])
            .args([
                "-thread_queue_size",
                "64",
                "-probesize",
                "32",
                "-analyzeduration",
                "1",
                "-f",
                "s16le",
                "-ar",
                "48000",
                "-ac",
                "1",
                "-i",
                "pipe:1",
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-vf",
                filter,
                "-c:a",
                "aac",
                "-b:a",
                "96000",
            ])
            .args([
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p4",
                "-rc",
                "vbr",
                "-b:v",
                &settings.bitrate.to_string(),
                "-g",
                "60",
                "-bf",
                "0",
                "-fps_mode:v",
                "passthrough",
                "-movflags",
                // Keep readable fragments during capture. On clean close FFmpeg
                // writes a normal MP4 index including the final partial GOP.
                "+hybrid_fragmented+frag_keyframe+empty_moov+default_base_moof",
                "-flush_packets",
                "1",
                "-f",
                "mp4",
            ])
            .arg(&partial);
        let child = cmd.spawn()?;
        drop(cmd);
        let audio = recording_audio::Track::start(writer, origin, status);
        Ok(Self {
            child,
            audio,
            origin,
            written: 0,
            previous: Vec::new(),
            partial,
            final_path,
            hour,
        })
    }
    fn push(&mut self, jpeg: &[u8]) -> Result<()> {
        let slot = frame_slot(self.origin, recording_audio::clock());
        let input = self.child.stdin.as_mut().context("encoder closed")?;
        // A sensor running at 28 Hz must still span a full second at 30 fps.
        // Repeat the last complete JPEG without a lossy decode/re-encode step.
        let previous = if self.previous.is_empty() {
            jpeg
        } else {
            &self.previous
        };
        while self.written < slot {
            input.write_all(previous)?;
            self.written += 1;
        }
        if self.written == slot {
            input.write_all(jpeg)?;
            self.written += 1;
        }
        Ok(())
    }

    fn finish(mut self, status: &Arc<RwLock<RuntimeStatus>>) -> Result<()> {
        drop(self.child.stdin.take());
        self.audio.finish();
        let result = self.child.wait()?;
        anyhow::ensure!(result.success(), "NVENC exit {result}");
        anyhow::ensure!(self.partial.metadata()?.len() > 1024, "empty MP4");
        fs::rename(&self.partial, &self.final_path)?;
        check_finished_recording(self.final_path, status.clone());
        Ok(())
    }
}
impl Session {
    pub fn start(id: Option<&str>, status: Arc<RwLock<RuntimeStatus>>) -> Result<Self> {
        h264::ffmpeg()?;
        let (_, device) = preferred_source_group(id)?.context("no camera")?;
        // Keep MediaCapture for sources with integrated audio and other camera models.
        anyhow::ensure!(
            !device.has_microphone && device.id.to_ascii_lowercase().contains("vid_5843&pid_a582"),
            "use standard capture"
        );
        let camera = ks::Camera::open(&device.id)?;
        update(&status, |s| {
            s.camera_id = device.id;
            s.camera_name = device.name;
            s.capture_backend = BACKEND.into();
            s.capture_status = "running".into();
            s.source_width = 3840;
            s.source_height = 2160;
            s.source_fps = 0.;
            s.last_error.clear();
            s.preview_error.clear();
        });
        let now = Instant::now();
        Ok(Self {
            camera,
            record: None,
            status,
            since: now,
            frames: 0,
            last_frame: now,
            last_preview: now - Duration::from_secs(1),
            last_user: now,
        })
    }
    fn stop_recording(&mut self) -> Result<()> {
        if let Some(rec) = self.record.take() {
            let result = rec.finish(&self.status);
            update(&self.status, |s| {
                s.recording_active = false;
                s.recording_file.clear();
                s.recording_status = "waiting".into();
            });
            result?;
        }
        Ok(())
    }
    pub fn tick(
        &mut self,
        settings: &Settings,
        record: bool,
        hour: u32,
        publish: Option<&PreviewPublisher>,
    ) -> Result<bool> {
        let (viewers, local) = self
            .status
            .read()
            .map(|s| (s.preview_clients, s.native_clients > 0))
            .unwrap_or_default();
        if self
            .record
            .as_ref()
            .is_some_and(|r| !record || r.hour != hour)
        {
            self.stop_recording()?;
        }
        if record || viewers > 0 || ai::host::enabled() {
            self.last_user = Instant::now();
        } else if self.last_user.elapsed() > Duration::from_secs(2) {
            return Ok(false);
        }
        if record && self.record.is_none() {
            let rec = Recording::start(settings, hour, self.status.clone())?;
            update(&self.status, |s| {
                s.recording_file = rec.partial.to_string_lossy().into_owned();
                s.recording_active = true;
                s.recording_status = "recording".into();
                s.encoder = "h264_nvenc".into();
                s.width = 1920;
                s.height = 1080;
                s.fps = 30.;
                s.recording_bitrate = settings.bitrate;
            });
            self.record = Some(rec);
        }
        let Some(jpeg) = self.camera.next()? else {
            anyhow::ensure!(
                self.last_frame.elapsed() < Duration::from_secs(3),
                "no valid MJPEG frames"
            );
            return Ok(true);
        };
        let now = Instant::now();
        self.last_frame = now;
        if let Some(rec) = &mut self.record {
            rec.push(&jpeg)?;
        }
        ai::host::submit(
            || Ok(jpeg.to_vec()),
            || {
                self.record
                    .as_ref()
                    .map(|r| r.partial.to_string_lossy().into_owned())
                    .unwrap_or_default()
            },
        );
        self.frames += 1;
        let elapsed = now.duration_since(self.since).as_secs_f64();
        if elapsed >= 2. {
            let fps = self.frames as f64 / elapsed;
            update(&self.status, |s| {
                s.source_fps = fps;
                s.preview_fps = if viewers > 0 { fps } else { 0. };
            });
            self.frames = 0;
            self.since = now;
        }
        if viewers > 0
            && let Some(send) = publish
        {
            let interval = preview_frame_interval(settings.fps);
            let due =
                local && (settings.fps >= 30 || now.duration_since(self.last_preview) >= interval);
            if due {
                self.last_preview = now;
            }
            let start = Instant::now();
            let result = send(PreviewFrame::Mjpeg(&jpeg, due));
            update(&self.status, |s| {
                s.preview_status = "running".into();
                s.preview_width = 3840;
                s.preview_height = 2160;
                s.preview_error = result.err().map(|e| e.to_string()).unwrap_or_default();
                s.preview_frame_bytes = jpeg.len();
                s.preview_encode_ms = start.elapsed().as_secs_f64() * 1000.;
            });
        } else {
            update(&self.status, |s| {
                s.preview_status = "idle".into();
                s.preview_width = 0;
                s.preview_height = 0;
                s.displayed_fps = 0.;
            });
        }
        if let Some(rec) = &mut self.record {
            rec.previous = jpeg;
        }
        Ok(true)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Err(e) = self.stop_recording() {
            set_error(&self.status, format!("recording finalize: {e:#}"));
        }
        update(&self.status, |s| {
            s.capture_backend = "Media Foundation".into();
            s.capture_status = "idle".into();
            s.source_fps = 0.;
        });
    }
}

#[test]
#[ignore = "Requires the UVC microphone, NVIDIA GPU and a local MJPEG sample"]
fn usb_aac_segment() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let settings = Settings {
        recording_root: temp.path().to_owned(),
        ..Settings::default()
    };
    let status = Arc::new(RwLock::new(RuntimeStatus::new(&settings)));
    let frame = fs::read(std::env::var("MONITOR_TEST_JPEG")?)?;
    let mut rec = Recording::start(&settings, 0, status.clone())?;
    let path = rec.final_path.clone();
    let start = Instant::now();
    for index in 0..144 {
        let due = start + Duration::from_secs_f64(index as f64 / 24.);
        thread::sleep(due.saturating_duration_since(Instant::now()));
        rec.push(&frame)?;
        rec.previous.clone_from(&frame);
    }
    assert!((178..=185).contains(&rec.written));
    rec.finish(&status)?;
    let mic = &status.read().unwrap().microphone_status;
    anyhow::ensure!(mic == "running", "microphone: {mic}");
    let decode = Command::new(h264::ffmpeg()?)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(&path)
        .args(["-map", "0:a:0", "-f", "s16le", "pipe:1"])
        .output()?;
    let video = Command::new(h264::ffmpeg()?)
        .args(["-loglevel", "error", "-nostdin", "-i"])
        .arg(&path)
        .args(["-map", "0:v:0", "-c", "copy", "-f", "framecrc", "pipe:1"])
        .output()?;
    let frames = String::from_utf8_lossy(&video.stdout)
        .lines()
        .filter(|line| line.starts_with("0,"))
        .count();
    let info = String::from_utf8_lossy(&decode.stderr);
    let length = decode.stdout.len() as f64 / 96_000.;
    eprintln!("audio {length:.3} s, {info}");
    anyhow::ensure!(
        decode.status.success()
            && info.contains("Audio: aac")
            && (5.8..6.4).contains(&length)
            && (length - frames as f64 / 30.0).abs() < 0.09
            && decode.stdout.iter().any(|&x| x != 0)
    );
    Ok(())
}
