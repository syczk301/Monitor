use super::*;
use std::io::{PipeWriter, Write};
use windows::{
    Win32::{
        Media::Audio::{
            AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, IMMDevice, WAVEFORMATEX,
        },
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
    },
    core::w,
};

const RATE: u64 = 48_000;
const TICKS: u64 = 10_000_000; // WASAPI packet timestamps are in 100 ns units.
const HOLD: u64 = TICKS / 10;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

pub(super) fn clock() -> u64 {
    static HZ: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let hz = *HZ.get_or_init(|| {
        let mut hz = 0;
        unsafe { QueryPerformanceFrequency(&mut hz) };
        hz
    });
    let mut now = 0;
    unsafe { QueryPerformanceCounter(&mut now) };
    (now as u128 * TICKS as u128 / hz as u128) as u64
}

// This UVC model exposes the microphone as a separate USB audio interface.
// Do not record from an unrelated default/virtual endpoint when it disappears.
fn camera_mic() -> Result<IMMDevice> {
    let devices: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(
            &MMDeviceEnumerator,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )?
    };
    let endpoints = unsafe { devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)? };
    for i in 0..unsafe { endpoints.GetCount()? } {
        let device = unsafe { endpoints.Item(i)? };
        let raw = unsafe { device.GetId()? };
        let id = unsafe { raw.to_string() };
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        let id = id?;
        let Some((_, guid)) = id.rsplit_once('.') else {
            continue;
        };
        let path = HSTRING::from(format!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{guid}\Properties"
        ));
        let mut text = [0u16; 512];
        let mut bytes = std::mem::size_of_val(&text) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                &path,
                w!("{b3f8fa53-0004-438e-9003-51a46e139bfc},2"),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if result.is_ok()
            && String::from_utf16_lossy(&text)
                .to_ascii_lowercase()
                .contains("vid_5843&pid_a582")
        {
            return Ok(device);
        }
    }
    anyhow::bail!("camera USB microphone unavailable")
}

struct Block {
    at: u64,
    samples: Vec<u8>,
}

fn capture(tx: &Sender<Block>, stop: &AtomicBool, status: &RwLock<RuntimeStatus>) -> Result<()> {
    let device = camera_mic()?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000,
            0,
            &format,
            None,
        )?;
    }
    let mic: IAudioCaptureClient = unsafe { client.GetService()? };
    unsafe { client.Start()? };
    if let Ok(mut s) = status.write() {
        s.microphone_status = "running".into();
    }
    let mut last = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if unsafe { mic.GetNextPacketSize()? } == 0 {
            anyhow::ensure!(
                last.elapsed() < Duration::from_secs(2),
                "no microphone packets"
            );
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        last = Instant::now();
        let (mut ptr, mut frames, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0);
        unsafe { mic.GetBuffer(&mut ptr, &mut frames, &mut flags, None, Some(&mut at))? };
        let len = frames as usize * 2;
        let samples = if ptr.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
            vec![0; len]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
        };
        unsafe { mic.ReleaseBuffer(frames)? };
        let now = clock();
        if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 || at.abs_diff(now) > TICKS {
            at = now.saturating_sub(frames as u64 * TICKS / RATE);
        }
        // The audio driver must keep draining even when the encoder backs up.
        let _ = tx.try_send(Block { at, samples });
    }
    unsafe { client.Stop()? };
    Ok(())
}

fn position(origin: u64, time: u64) -> u64 {
    time.saturating_sub(origin) * RATE / TICKS
}

fn pad(out: &mut impl Write, cursor: &mut u64, end: u64) -> std::io::Result<()> {
    let silence = [0u8; 9600];
    while *cursor < end {
        let n = (end - *cursor).min(4800);
        out.write_all(&silence[..2 * n as usize])?;
        *cursor += n;
    }
    Ok(())
}

fn write_block(
    out: &mut impl Write,
    cursor: &mut u64,
    start: u64,
    samples: &[u8],
) -> std::io::Result<()> {
    // Ignore sub-ms QPC jitter. Correct clock drift and gaps at their real timestamps.
    let start = if start.abs_diff(*cursor) < 48 {
        *cursor
    } else {
        start
    };
    pad(out, cursor, start)?;
    let skip = ((*cursor - start) as usize * 2).min(samples.len());
    out.write_all(&samples[skip..])?;
    *cursor += ((samples.len() - skip) / 2) as u64;
    Ok(())
}

pub(super) struct Track {
    stop: Arc<AtomicBool>,
    end: Arc<std::sync::OnceLock<u64>>,
    writer: thread::JoinHandle<std::io::Result<()>>,
    mic: thread::JoinHandle<()>,
}

impl Track {
    pub(super) fn start(
        mut pipe: PipeWriter,
        origin: u64,
        status: Arc<RwLock<RuntimeStatus>>,
    ) -> Self {
        let (tx, rx) = bounded::<Block>(64);
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let mic = thread::spawn(move || {
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .is_err()
            {
                tracing::error!("cannot initialize microphone COM");
                return;
            }
            while !done.load(Ordering::Acquire) {
                if let Err(e) = capture(&tx, &done, &status) {
                    tracing::warn!("recording audio unavailable, inserting silence: {e:#}");
                    update(&status, |s| s.microphone_status = format!("error: {e}"));
                    for _ in 0..40 {
                        if done.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
            drop(tx);
            unsafe { CoUninitialize() };
        });
        let done = stop.clone();
        let end = Arc::new(std::sync::OnceLock::new());
        let cutoff = end.clone();
        let writer = thread::spawn(move || {
            let mut cursor = 0;
            loop {
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(block) => write_block(
                        &mut pipe,
                        &mut cursor,
                        position(origin, block.at),
                        &block.samples,
                    )?,
                    Err(_) if done.load(Ordering::Acquire) => break,
                    Err(err) => {
                        pad(
                            &mut pipe,
                            &mut cursor,
                            position(origin, clock().saturating_sub(HOLD)),
                        )?;
                        if err.is_disconnected() {
                            thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
            }
            pad(
                &mut pipe,
                &mut cursor,
                position(origin, *cutoff.get().unwrap()),
            )
        });
        Self {
            stop,
            end,
            writer,
            mic,
        }
    }

    pub(super) fn finish(self) {
        let _ = self.end.set(clock());
        self.stop.store(true, Ordering::Release);
        let _ = self.mic.join();
        if !matches!(self.writer.join(), Ok(Ok(()))) {
            tracing::error!("recording audio pipe closed unexpectedly");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aligns_dropouts_and_overlaps() {
        let mut out = Vec::new();
        let mut cursor = 0;
        write_block(&mut out, &mut cursor, 0, &[1; 960]).unwrap();
        write_block(&mut out, &mut cursor, 960, &[2; 960]).unwrap();
        write_block(&mut out, &mut cursor, 1200, &[3; 960]).unwrap();
        assert_eq!(cursor, 1680);
        assert_eq!(&out[960..1920], &[0; 960]);
        assert_eq!(&out[2880..], &[3; 480]);
        assert_eq!(position(99, 99 + 3600 * TICKS), 3600 * RATE);
    }
}
