mod api;
mod decoder;
mod design;
use design::*;
use views::{card, column, hint, row};

mod pages;
mod player;
mod views;
mod zoom;
use super::{CMD_RECORDINGS, CMD_START, CMD_STOP, UI_STATE, handle_command};
use api::Api;
use gpui::{prelude::*, *};
use monitor_media::RuntimeStatus;
#[cfg(test)]
use monitor_web::PreviewGuard;
use monitor_web::PreviewHub;
use pages::{Page, Workspace};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
#[cfg(debug_assertions)]
pub(crate) use views::hardware_check;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    },
};

thread_local! {
    static PANEL: Cell<Option<HWND>> = const { Cell::new(None) };
}

pub(super) fn restore() -> bool {
    let Some(hwnd) = PANEL.get() else {
        return false;
    };
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if IsIconic(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

fn visible() -> bool {
    PANEL
        .get()
        .is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() })
}

pub(super) fn run((state, handle): (monitor_web::WebState, tokio::runtime::Handle)) {
    let preview = state.preview.clone();
    let api = Api {
        local: Some((preview.clone(), state.runtime.clone())),
        handle,
        settings: state.settings.clone(),
        routes: monitor_web::router(state),
    };
    let (runtime, url) = {
        let state = UI_STATE.get().unwrap().lock().unwrap();
        (state.runtime.clone(), state.dashboard_url.clone())
    };
    Application::new().with_assets(Assets).run(move |cx| {
        if let Err(error) = open_panel(cx, preview, runtime, url, api) {
            tracing::error!("GPUI window failed: {error:#}");
            super::message_box(&format!(
                "无法创建监控窗口，请使用 --tray-only 启动。\n{error}"
            ));
            cx.quit();
        }
    });
    PANEL.set(None);
}

fn open_panel(
    cx: &mut App,
    preview: PreviewHub,
    runtime: Arc<RwLock<RuntimeStatus>>,
    url: String,
    api: Api,
) -> anyhow::Result<Entity<Panel>> {
    gpui_component::init(cx);
    gpui_component::Theme::change(gpui_component::ThemeMode::Light, None, cx);
    let mut panel = None;
    let bounds = Bounds::centered(None, size(px(1216.), px(768.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(800.), px(500.))),
            titlebar: Some(TitlebarOptions {
                title: Some("智能监控".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| {
            let RawWindowHandle::Win32(handle) =
                HasWindowHandle::window_handle(&*window).unwrap().as_raw()
            else {
                unreachable!()
            };
            let hwnd = HWND(handle.hwnd.get() as _);
            PANEL.set(Some(hwnd));
            window.on_window_should_close(cx, move |_, _| {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                false
            });
            let view = cx.new(|cx| Panel::new(preview, runtime, url, api, window, cx));
            panel = Some(view.clone());
            cx.new(|cx| gpui_component::Root::new(view, window, cx))
        },
    )?;
    cx.activate(true);
    Ok(panel.unwrap())
}

fn native_image(frame: monitor_web::LocalFrame) -> anyhow::Result<Arc<RenderImage>> {
    let frame = match frame {
        monitor_web::LocalFrame::Jpeg(bytes) => return decode(&bytes),
        monitor_web::LocalFrame::Raw(frame) => frame,
    };
    let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels)
        .ok_or_else(|| anyhow::anyhow!("invalid native BGRA frame"))?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

fn decode(jpeg: &[u8]) -> anyhow::Result<Arc<RenderImage>> {
    use zune_jpeg::{
        JpegDecoder,
        zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
    };
    // Decode straight to the GPUI texture layout without two full RGB conversions.
    let options = DecoderOptions::default()
        .set_max_width(4096)
        .set_max_height(4096)
        .jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let bytes = decoder.decode()?;
    let (w, h) = decoder
        .dimensions()
        .ok_or_else(|| anyhow::anyhow!("JPEG dimensions unavailable"))?;
    let pixels = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
        .ok_or_else(|| anyhow::anyhow!("invalid BGRA frame"))?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

struct Panel {
    zoom: zoom::Zoom,
    status: RuntimeStatus,
    frame: Option<Arc<RenderImage>>,
    received: Option<Instant>,
    invalid_frame: bool,
    rates: std::collections::VecDeque<f64>,
    workspace: Workspace,
    _refresh: Task<()>,
}

impl Panel {
    fn new(
        preview: PreviewHub,
        runtime: Arc<RwLock<RuntimeStatus>>,
        url: String,
        api: Api,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let status = runtime.read().unwrap().clone();
        let workspace = Workspace::new(window, cx, url, api);
        let page = workspace.page.clone();
        let refresh = cx.spawn(async move |this, cx| {
            let mut sample = Instant::now();
            let mut shown = 0u32;
            let mut viewer = None;
            let mut last_status = Instant::now();
            loop {
                if !visible() || page.get() != Page::Local {
                    if viewer.take().is_some() {
                        let _ = this.update(cx, |panel, cx| {
                            panel.clear(cx);
                            panel.rates.clear();
                            cx.notify();
                        });
                    }
                    if page.get() != Page::Local {
                        if this.update(cx, |panel, cx| panel.tick(cx)).is_err() {
                            break;
                        }
                    }
                    let fast = visible() && matches!(page.get(), Page::Monitor | Page::Recordings);
                    Timer::after(Duration::from_millis(if fast { 6 } else { 150 })).await;
                    continue;
                }
                if viewer.is_none() {
                    viewer = Some(preview.subscribe_native(runtime.clone()));
                    sample = Instant::now();
                    shown = 0;
                }
                let frame = match viewer
                    .as_mut()
                    .and_then(|(_, frames)| frames.try_recv().ok())
                {
                    Some(frame) => Some(
                        cx.background_executor()
                            .spawn(async move { native_image(frame) })
                            .await,
                    ),
                    None => None,
                };
                if matches!(frame, Some(Ok(_))) {
                    shown += 1;
                }
                if sample.elapsed() >= Duration::from_secs(2) {
                    if let Ok(mut s) = runtime.write() {
                        s.displayed_fps = shown as f64 / sample.elapsed().as_secs_f64();
                    }
                    sample = Instant::now();
                    shown = 0;
                }
                let status = if last_status.elapsed() >= Duration::from_millis(500) {
                    last_status = Instant::now();
                    runtime.read().ok().map(|s| s.clone())
                } else {
                    None
                };
                if (frame.is_some() || status.is_some())
                    && this
                        .update(cx, |panel, cx| {
                            if let Some(status) = status {
                                if panel.rates.len() == 40 {
                                    panel.rates.pop_front();
                                }
                                panel.rates.push_back(status.displayed_fps);
                                panel.status = status;
                            }
                            if let Some(result) = frame {
                                panel.clear(cx);
                                match result {
                                    Ok(image) => {
                                        panel.frame = Some(image);
                                        panel.received = Some(Instant::now());
                                    }
                                    Err(_) => panel.invalid_frame = true,
                                }
                            } else if panel
                                .received
                                .is_some_and(|at| at.elapsed() >= Duration::from_secs(3))
                            {
                                panel.clear(cx);
                            }
                            cx.notify();
                        })
                        .is_err()
                {
                    break;
                }
                Timer::after(Duration::from_millis(4)).await;
            }
        });
        Self {
            status,
            frame: None,
            received: None,
            invalid_frame: false,
            rates: Default::default(),
            zoom: Default::default(),
            workspace,
            _refresh: refresh,
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.frame.take() {
            cx.drop_image(old, None);
        }
        self.received = None;
        self.invalid_frame = false;
    }
}

const MUTED: u32 = 0x52647c;
const GREEN: u32 = 0x087355;
const RED: u32 = 0xb72943;

fn button(label: &'static str, primary: bool, action: fn()) -> impl IntoElement {
    design::tool_base()
        .id(label)
        .when(primary, |v| {
            v.bg(rgb(0x3166d2))
                .border_color(rgb(0x4578e8))
                .text_color(rgb(0xffffff))
        })
        .hover(move |v| v.bg(rgb(if primary { 0x2154b9 } else { HOVER })))
        .when_some(command_icon(label), |v, i| {
            v.child(icon(i, 15.).text_color(rgb(if primary { 0xffffff } else { MUTED })))
        })
        .on_click(move |_, _, cx| {
            // Win32 dialogs run a nested message pump. Leave the GPUI update first.
            cx.spawn(async move |cx| {
                action();
                let _ = cx.refresh();
            })
            .detach();
        })
        .child(label)
}

fn recording_actions() -> [AnyElement; 3] {
    [
        button("持续录像", true, || handle_command(CMD_START)).into_any_element(),
        button("定时录像", false, || {
            super::set_recording(monitor_storage::RecordingMode::Schedule)
        })
        .into_any_element(),
        button("关闭录像", false, || handle_command(CMD_STOP)).into_any_element(),
    ]
}

fn metric(symbol: &'static str, label: &'static str, value: String) -> Div {
    row()
        .flex_none()
        .py_1()
        .child(icon(symbol, 15.))
        .child(hint(label))
        .child(div().flex_1())
        .child(
            div()
                .font_family("Segoe UI")
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.workspace.page.get();
        let focus = window.is_fullscreen()
            && matches!(page, Page::Local | Page::Monitor | Page::Recordings);
        let shell = div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Microsoft YaHei UI")
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_sm()
            .when(!focus, |s| {
                s.flex_row().child(self.workspace.navigation(window, cx))
            })
            .when(focus, |s| {
                s.child(
                    row()
                        .justify_end()
                        .px_3()
                        .pt_2()
                        .child(pages::fullscreen(window)),
                )
            });
        match page {
            Page::Local => shell.child(self.local(window, cx)),
            Page::System => shell.child(self.workspace.system(window, cx)),
            _ => shell.child(self.native_view(window, cx)),
        }
    }
}

impl Panel {
    fn local(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let s = &self.status;
        let error = [
            &s.last_error,
            &s.recording_validation_error,
            &s.preview_error,
        ]
        .into_iter()
        .find(|e| !e.is_empty());
        let name = if s.camera_name.is_empty() {
            "本机摄像头"
        } else {
            &s.camera_name
        };
        let recording = match s.recording_status.as_str() {
            _ if s.recording_active => "正在录像",
            "schedule-waiting" => "等待定时录像",
            "error" => "录像异常",
            "off" => "录像已关闭",
            _ => "等待录像",
        };
        let mut video = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(if self.frame.is_some() {
                0x101621
            } else {
                SURFACE
            }))
            .flex()
            .items_center()
            .justify_center();
        if let Some(frame) = &self.frame {
            video = video.child(self.zoom_image(frame.clone(), cx));
        } else {
            video = video.child(empty(
                "video-off",
                if self.invalid_frame {
                    "画面解码失败，正在重试"
                } else if error.is_some() {
                    "暂时没有画面"
                } else {
                    "正在等待摄像头画面…"
                },
            ));
        }
        let wide = window.viewport_size().width >= px(1000.);
        let header = row()
            .flex_none()
            .child(icon("camera", 18.).text_color(rgb(ACCENT)))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_owned()),
            )
            .when(monitor_media::ai::host::enabled(), |v| {
                let ai = monitor_media::ai::host::state();
                let label = if !ai.error.is_empty() { "AI 异常".into() } else if ai.engine.is_empty() { "AI 加载中".into() } else { format!("{} 人", ai.people.len()) };
                v.child(row().gap_1().text_color(rgb(if ai.error.is_empty(){ACCENT}else{RED})).child(icon("users",16.)).child(label))
            })
            .child(self.zoom_controls(cx))
            .child(if self.frame.is_some() {
                badge("实时", GREEN)
            } else if error.is_some() {
                badge("异常", RED)
            } else {
                badge("连接中", MUTED)
            });
        let mut main = card()
            .flex_1()
            .p_3()
            .child(header)
            .child(video.border_1().border_color(rgb(LINE)))
            .when_some(error, |v, e| {
                v.child(div().truncate().text_color(rgb(RED)).child(e.clone()))
            });
        if window.is_fullscreen() {
            return column().flex_1().p_2().child(main);
        }
        let short = window.viewport_size().height < px(700.);
        let scale = self.rates.iter().copied().fold(30.0, f64::max);
        let graph = div()
            .flex()
            .h(px(if wide { 52. } else { 32. }))
            .gap(px(2.))
            .items_end()
            .flex_none()
            .children((0usize..40).map(|i| {
                let rate = i
                    .checked_sub(40usize - self.rates.len())
                    .and_then(|n| self.rates.get(n))
                    .copied()
                    .unwrap_or_default();
                div()
                    .flex_1()
                    .rounded_sm()
                    .bg(rgb(if rate > 0. { 0x679af1 } else { LINE }))
                    .h(relative((rate / scale).clamp(0.04, 1.) as f32))
            }));
        let details = card()
            .flex_none()
            .gap_2()
            .when(short, |v| v.p_3().gap_1())
            .child(section("activity", "预览性能"))
            .child(
                row()
                    .items_end()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT))
                            .child(format!("{:.1}", s.displayed_fps)),
                    )
                    .child(hint("FPS"))
                    .child(div().flex_1())
                    .child(hint("近 20 秒")),
            )
            .child(graph)
            .child(metric(
                "monitor",
                "本机预览",
                if s.preview_width == 0 {
                    "—".into()
                } else {
                    format!("{} × {}", s.preview_width, s.preview_height)
                },
            ))
            .child(metric(
                "gauge",
                "采集帧率",
                format!("{:.1} FPS", s.source_fps),
            ))
            .child(metric(
                "timer",
                "取帧耗时",
                format!("{:.1} ms", s.preview_encode_ms),
            ))
            .child(metric(
                "file-video",
                "录像输出",
                if s.recording_active {
                    format!("{} × {}", s.width, s.height)
                } else {
                    "—".into()
                },
            ))
            .child(
                row()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .justify_between()
                    .child(hint(format!("视频连接   {}", s.preview_clients)))
                    .child(hint(format!("音频连接   {}", s.audio_clients))),
            );
        let controls = card()
            .flex_none()
            .child(
                row()
                    .justify_between()
                    .child(section("circle-dot", "录像"))
                    .child(badge(
                        recording,
                        if s.recording_active || s.recording_status == "error" {
                            RED
                        } else {
                            MUTED
                        },
                    )),
            )
            .when(short, |v| v.p_3().gap_1())
            .when(!short, |v| v.children(recording_actions()))
            .child(hint("长期计划请在设备管理中设置"))
            .when(short && !s.recording_file.is_empty(), |v| {
                v.child(
                    hint(s.recording_file.clone())
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap(),
                )
            });
        main = main.child(
            row()
                .flex_wrap()
                .when(short, |v| v.children(recording_actions()))
                .when(!short, |v| {
                    v.child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            hint(if s.recording_file.is_empty() {
                                "关闭窗口后，服务继续在托盘运行".to_string()
                            } else {
                                s.recording_file.clone()
                            })
                            .whitespace_nowrap(),
                        ),
                    )
                })
                .child(button("录像目录", false, || {
                    handle_command(CMD_RECORDINGS)
                })),
        );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            // Keep the camera's intrinsic frame width out of the sidebar layout.
            .min_w_0()
            .p_4()
            .gap_4()
            .child(main)
            .child(
                column()
                    .id("preview-inspector")
                    .w(px(if wide { 278. } else { 238. }))
                    .flex_none()
                    .overflow_y_scroll()
                    .child(controls)
                    .child(details),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, PreviewGuard, RuntimeStatus, RwLock, decode};
    use monitor_storage::Settings;

    pub(super) fn red_frame() -> Vec<u8> {
        red_frame_at(64, 36)
    }

    pub(super) fn red_frame_at(width: u32, height: u32) -> Vec<u8> {
        let mut data = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut data)
            .encode(
                &[255, 0, 0].repeat((width * height) as usize),
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        data
    }

    #[test]
    fn jpeg_to_bgra() {
        let frame = decode(&red_frame()).unwrap();
        let data = frame.as_bytes(0).unwrap();
        assert_eq!(data.len(), 64 * 36 * 4);
        assert!(data[0] < 8 && data[1] < 8 && data[2] > 247 && data[3] == 255);
        assert!(decode(b"invalid jpeg").is_err());
    }

    #[test]
    fn independent_preview_clients() {
        let runtime = Arc::new(RwLock::new(RuntimeStatus::new(&Settings::default())));
        let web = PreviewGuard::new(runtime.clone());
        let desktop = PreviewGuard::new(runtime.clone());
        assert_eq!(runtime.read().unwrap().preview_clients, 2);
        drop(desktop);
        assert_eq!(runtime.read().unwrap().preview_clients, 1);
        drop(web);
        assert_eq!(runtime.read().unwrap().preview_clients, 0);
    }
}
