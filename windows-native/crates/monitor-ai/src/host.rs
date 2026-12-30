use super::*;
use anyhow::Context;
use crossbeam_channel::{Sender, bounded};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Mutex, OnceLock, RwLock,
        atomic::{AtomicU8, Ordering::*},
    },
    time::{Duration, Instant},
};
static MODE: AtomicU8 = AtomicU8::new(0);
static TX: OnceLock<Sender<Frame>> = OnceLock::new();
static DATA: OnceLock<PathBuf> = OnceLock::new();
static STATE: RwLock<Option<(Instant, State)>> = RwLock::new(None);
static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
struct Frame(Header, Vec<u8>, Instant);
pub fn path() -> PathBuf {
    DATA.get().cloned().unwrap_or_default().join("people.db")
}
pub fn mode() -> u8 {
    MODE.load(Acquire)
}
pub fn enabled() -> bool {
    mode() > 0
}
pub fn configure(value: u8) -> Result<()> {
    anyhow::ensure!(value <= 4);
    let data = DATA.get().context("AI 未初始化")?;
    fs::write(data.join("people.mode"), value.to_string())?;
    MODE.store(value, Release);
    if let Ok(mut s) = STATE.write() {
        *s = None;
    }
    Ok(())
}
pub fn state() -> State {
    if !enabled() {
        return State::default();
    }
    STATE
        .read()
        .ok()
        .and_then(|s| {
            s.as_ref()
                .filter(|(at, v)| {
                    at.elapsed()
                        < Duration::from_millis(if v.error.is_empty() { 1600 } else { 6000 })
                })
                .map(|(_, v)| v.clone())
        })
        .unwrap_or_default()
}
pub fn init(data: PathBuf) -> Result<()> {
    let (tx, rx) = bounded::<Frame>(1);
    let value = fs::read_to_string(data.join("people.mode"))
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .filter(|v| *v <= 4)
        .unwrap_or(0);
    let _ = DATA.set(data);
    let _ = TX.set(tx);
    let exe = std::env::current_exe()?
        .parent()
        .context("exe")?
        .join("monitor-ai.exe");
    std::thread::Builder::new()
        .name("ai-feed".into())
        .spawn(move || {
            let mut child = None;
            let mut since = Instant::now();
            let mut last_input = since;
            let mut count = 0;
            let mut fps = 0.;
            let mut retry = Instant::now();
            let mut clean = None;
            loop {
                if clean.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(3600)) {
                    if path().exists() {
                        let _ = database(&path())
                            .and_then(|db| purge(&db, chrono::Utc::now().timestamp_millis()));
                    }
                    clean = Some(Instant::now());
                }
                let Ok(frame) = rx.recv_timeout(Duration::from_millis(800)) else {
                    // A short camera stall must not destroy active tracks.
                    if !enabled() || last_input.elapsed() > Duration::from_secs(4) {
                        child = None;
                    }
                    continue;
                };
                last_input = Instant::now();
                if !enabled()
                    || frame.0.face != (mode() == 4)
                    || frame.0.reid != (mode() >= 3)
                    || frame.0.snapshots != (mode() >= 2)
                    || Instant::now() < retry
                    || frame.2.elapsed() > Duration::from_millis(650)
                {
                    continue;
                }
                let result = (|| -> Result<State> {
                    if child.is_none() {
                        child = Some(Worker::start(&exe)?);
                        since = Instant::now();
                        count = 0;
                        fps = 0.;
                    }
                    child.as_mut().context("AI")?.infer(frame)
                })();
                if !enabled() {
                    child = None;
                    continue;
                }
                let s = match result {
                    Ok(mut s) => {
                        count += 1;
                        if since.elapsed().as_secs_f32() >= 2. {
                            fps = count as f32 / since.elapsed().as_secs_f32();
                            count = 0;
                            since = Instant::now();
                        }
                        s.fps = fps;
                        s
                    }
                    Err(e) => {
                        child = None;
                        retry = Instant::now() + Duration::from_secs(5);
                        State {
                            error: format!("AI 启动或推理失败 · {e:#}"),
                            ..Default::default()
                        }
                    }
                };
                if let Ok(mut state) = STATE.write() {
                    *state = Some((Instant::now(), s));
                }
            }
        })?;
    MODE.store(value, Release);
    Ok(())
}
pub fn submit(jpeg: impl FnOnce() -> Result<Vec<u8>>, clip: impl FnOnce() -> String) {
    if !enabled() {
        return;
    }
    let Some(tx) = TX.get() else { return };
    let Ok(mut next) = NEXT.try_lock() else {
        return;
    };
    let now = Instant::now();
    if next.is_some_and(|t| now < t) || tx.is_full() {
        return;
    }
    let busy = STATE
        .try_read()
        .ok()
        .is_some_and(|s| s.as_ref().is_some_and(|(_, s)| !s.people.is_empty()));
    *next = Some(now + Duration::from_millis(if busy { 95 } else { 300 }));
    if let Ok(buf) = jpeg() {
        let h = Header {
            time: chrono::Utc::now().timestamp_millis(),
            clip: clip(),
            len: buf.len(),
            snapshots: mode() >= 2,
            reid: mode() >= 3,
            face: mode() == 4,
        };
        let _ = tx.try_send(Frame(h, buf, now));
    }
}
struct Worker(Child, BufReader<std::process::ChildStdout>);
impl Worker {
    fn start(exe: &Path) -> Result<Self> {
        let mut child = Command::new(exe)
            .arg(path())
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let reader = BufReader::new(child.stdout.take().context("AI stdout")?);
        Ok(Self(child, reader))
    }
    fn infer(&mut self, frame: Frame) -> Result<State> {
        let tx = self.0.stdin.as_mut().context("AI stdin")?;
        serde_json::to_writer(&mut *tx, &frame.0)?;
        tx.write_all(b"\n")?;
        tx.write_all(&frame.1)?;
        let mut line = String::new();
        anyhow::ensure!(self.1.read_line(&mut line)? > 0, "推理进程已退出");
        Ok(serde_json::from_str(&line)?)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
