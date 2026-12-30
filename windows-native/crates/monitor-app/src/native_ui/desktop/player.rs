use super::api::Frame;
use anyhow::{Context, Result, ensure};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::DirectX::Direct3D11::IDirect3DSurface,
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerFailedEventArgs},
    },
    Storage::StorageFile,
    Win32::{
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGISurface},
        },
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
            WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface,
        },
    },
    core::{HSTRING, IInspectable, Interface},
};

#[derive(Clone, Copy)]
pub enum Command {
    Toggle,
    Seek(f64),
    Mute(bool),
}

#[derive(Clone, Default)]
pub struct Progress {
    pub seconds: f64,
    pub duration: f64,
    pub playing: bool,
}

pub struct Player {
    pub commands: Sender<Command>,
    pub progress: watch::Receiver<Progress>,
}

impl Player {
    pub fn start(
        path: std::path::PathBuf,
        temp: Option<tempfile::TempDir>,
        frames: watch::Sender<Option<Frame>>,
        error: Sender<String>,
    ) -> Self {
        let (commands, rx) = mpsc::channel();
        let (tx, progress) = watch::channel(Progress::default());
        std::thread::spawn(move || {
            if let Err(e) = play(&path, rx, frames, tx) {
                let _ = error.send(format!("回放失败：{e:#}"));
            }
            drop(temp);
        });
        Self { commands, progress }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Decoder(MediaPlayer);
impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

fn play(
    path: &Path,
    commands: Receiver<Command>,
    frames: watch::Sender<Option<Frame>>,
    progress: watch::Sender<Progress>,
) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _apartment = Apartment;
    let file =
        StorageFile::GetFileFromPathAsync(&HSTRING::from(dunce::simplified(path).as_os_str()))?
            .join()?;
    let source = MediaSource::CreateFromStorageFile(&file)?;
    let decoder = Decoder(MediaPlayer::new()?);
    let player = &decoder.0;
    player.SetIsVideoFrameServerEnabled(true)?;
    let ready = Arc::new(AtomicBool::new(false));
    let signal = ready.clone();
    player.VideoFrameAvailable(&TypedEventHandler::<MediaPlayer, IInspectable>::new(
        move |_, _| {
            signal.store(true, Ordering::Release);
            Ok(())
        },
    ))?;
    let failed = Arc::new(AtomicBool::new(false));
    let flag = failed.clone();
    player.MediaFailed(
        &TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, _| {
            flag.store(true, Ordering::Release);
            Ok(())
        }),
    )?;
    player.SetSource(&source)?;
    let session = player.PlaybackSession()?;
    player.Play()?;
    let mut pending_seek = None;
    let mut surface = None;
    let started = Instant::now();
    let mut last = started;
    while !frames.is_closed() {
        ensure!(!failed.load(Ordering::Acquire), "无法解码该录像");
        ensure!(
            surface.is_some() || started.elapsed() < Duration::from_secs(15),
            "等待视频帧超时"
        );
        let duration = session.NaturalDuration()?.Duration as f64 / 1e7;
        if duration > 0. && let Some(t) = pending_seek.take() {
            session.SetPosition(TimeSpan { Duration: (f64::min(t, duration)*1e7) as i64 })?;
        }
        let seconds = session.Position()?.Duration as f64 / 1e7;
        let playing = session.PlaybackState()? == MediaPlaybackState::Playing;
        if last.elapsed() >= Duration::from_millis(150) {
            progress.send_replace(Progress {
                duration,
                seconds,
                playing,
            });
            last = Instant::now();
        }
        if ready.swap(false, Ordering::AcqRel) {
            let (w, h) = (session.NaturalVideoWidth()?, session.NaturalVideoHeight()?);
            if w > 0 && h > 0 {
                if surface.is_none() {
                    surface = Some(Surface::new(w, h)?);
                }
                let image = surface.as_ref().unwrap().read(player)?;
                frames.send_replace(Some(image));
            }
        }
        match commands.recv_timeout(Duration::from_millis(12)) {
            Ok(Command::Toggle) if playing => player.Pause()?,
            Ok(Command::Toggle) => {
                if duration > 0. && seconds >= duration - 0.05 {
                    session.SetPosition(TimeSpan { Duration: 0 })?;
                }
                player.Play()?;
            }
            Ok(Command::Seek(t)) if duration <= 0. => pending_seek = Some(t.max(0.)),
            Ok(Command::Seek(t)) => session.SetPosition(TimeSpan {
                Duration: (t.max(0.).min(duration) * 1e7) as i64,
            })?,
            Ok(Command::Mute(mute)) => player.SetIsMuted(mute)?,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Ok(())
}

struct Surface {
    target: IDirect3DSurface,
    texture: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    width: u32,
    height: u32,
}
impl Surface {
    fn new(w: u32, h: u32) -> Result<Self> {
        let factor = (1280.0 / w as f64).min(900.0 / h as f64).min(1.);
        let width = ((w as f64 * factor).round() as u32).max(2) & !1;
        let height = ((h as f64 * factor).round() as u32).max(2) & !1;
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("未找到 D3D11 设备")?;
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                ..Default::default()
            };
            let mut texture = None;
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.context("无法创建视频纹理")?;
            let target =
                CreateDirect3D11SurfaceFromDXGISurface(&texture.cast::<IDXGISurface>()?)?.cast()?;
            desc.BindFlags = 0;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            Ok(Self {
                target,
                texture,
                staging: staging.context("无法读取视频纹理")?,
                context: context.context("D3D11 上下文不可用")?,
                width,
                height,
            })
        }
    }
    fn read(&self, player: &MediaPlayer) -> Result<Frame> {
        player.CopyFrameToVideoSurface(&self.target)?;
        let mut pixels = image::RgbaImage::new(self.width, self.height);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // The mapped staging texture is BGRA with driver-provided row padding.
        // Copy only visible pixels and release the map before handing the frame to GPUI.
        unsafe {
            self.context.CopyResource(&self.staging, &self.texture);
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for (y, row) in pixels.chunks_exact_mut(self.width as usize * 4).enumerate() {
                let start = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                std::ptr::copy_nonoverlapping(start, row.as_mut_ptr(), row.len());
            }
            self.context.Unmap(&self.staging, 0);
        }
        Ok(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            pixels,
        )])))
    }
}

#[test]
#[ignore = "Requires local playback hardware and MONITOR_TEST_MP4"]
fn aac_playback_and_seek() -> Result<()> {
    let path = std::path::PathBuf::from(std::env::var_os("MONITOR_TEST_MP4").context("missing clip")?);
    let (frames, mut rx) = watch::channel(None);
    let (errors, err) = mpsc::channel();
    let player = Player::start(path, None, frames, errors);
    let start = Instant::now();
    let mut count = 0;
    let mut sought = false;
    let mut tail = false;
    while start.elapsed() < Duration::from_secs(18) {
        if let Ok(message) = err.try_recv() { anyhow::bail!(message); }
        if rx.has_changed().unwrap_or(false) && rx.borrow_and_update().is_some() { count += 1; }
        let p = player.progress.borrow().clone();
        if p.playing && p.seconds > 1.5 && !sought && p.duration > 6.0 {
            player.commands.send(Command::Seek(p.duration / 2.0))?;
            sought = true;
        }
        if sought && !tail && p.playing && p.seconds > p.duration / 2.0 + 1.5 && count > 20 {
            eprintln!("decoded {count} frames, playing at {:.3}/{:.3} s after seek", p.seconds, p.duration);
            player.commands.send(Command::Seek(p.duration - 1.5))?;
            tail = true;
        }
        if tail && p.playing && p.seconds >= p.duration - 0.30 {
            eprintln!("tail playback {:.3}/{:.3} s", p.seconds, p.duration);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!("playback or seek timed out after {count} frames");
}
