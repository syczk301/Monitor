mod devices;
#[cfg(debug_assertions)]
mod hardware;
#[cfg(debug_assertions)]
pub(crate) use hardware::hardware_check;
mod history;
mod recordings;
mod people;
use super::{
    MUTED, Page, Panel, RED,
    api::{Frame, Worker},
    design::*,
    player::Player,
    visible,
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use serde_json::{Value as V, json};
use std::{
    collections::BTreeSet,
    sync::mpsc,
    time::{Duration, Instant},
};
use tokio::sync::watch;

type Cx<'a> = Context<'a, Panel>;
type Field = Entity<InputState>;
fn field(placeholder: &'static str, text: &str, w: &mut Window, cx: &mut Cx) -> Field {
    cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder(placeholder)
            .default_value(text.to_owned())
    })
}
fn text(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
fn list(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) fn row() -> Div {
    div().flex().items_center().gap_2()
}
pub(super) fn column() -> Div {
    div().flex().flex_col().gap_3().min_w_0().min_h_0()
}
pub(super) fn card() -> Div {
    column()
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .rounded_lg()
        .p_4()
}
pub(super) fn hint(s: impl Into<SharedString>) -> Div {
    div().text_color(rgb(MUTED)).text_xs().child(s.into())
}
fn action(
    cx: &Cx,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    click: impl Fn(&mut Panel, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let id = id.into();
    let item = id.starts_with("camera-") || id.starts_with("node-") || id.starts_with("clip-");
    let symbol = command_icon(label.as_ref());
    div()
        .id(id)
        .cursor_pointer()
        .flex_none()
        .rounded_md()
        .px_3()
        .py_2()
        .border_1()
        .border_color(rgb(if active { 0xa8c8fc } else { LINE }))
        .bg(rgb(if active { SELECTED } else { CONTROL }))
        .when(active, |d| {
            d.text_color(rgb(ACCENT)).font_weight(FontWeight::SEMIBOLD)
        })
        .hover(|d| d.bg(rgb(HOVER)))
        .when_some(symbol, |d, s| {
            d.flex()
                .items_center()
                .gap_2()
                .justify_center()
                .child(icon(s, 15.).text_color(rgb(if active { ACCENT } else { MUTED })))
        })
        .child(
            div()
                .when(item, |v| {
                    v.w_full().min_w_0().overflow_hidden().whitespace_nowrap()
                })
                .child(label),
        )
        .on_click(cx.listener(move |p, _, w, cx| {
            click(p, w, cx);
            cx.notify()
        }))
}

pub(super) struct Data {
    people: people::Browser,
    timeline: people::Timeline,
    legacy: bool,
    person_name: Field,
    marks: Vec<(f64,f64)>,
    generation: u64,
    busy: bool,
    notice: String,
    error: String,
    cameras: V,
    capture: V,
    stats: V,
    visits: V,
    report: V,
    clips: V,
    catalog: recordings::Catalog,

    stream: String,
    audio_url: String,
    live: Option<Worker>,
    audio: Option<Worker>,
    frames: watch::Receiver<Option<Frame>>,
    hardware: watch::Receiver<bool>,
    displayed: (Instant, u32, f64),
    image: Option<Frame>,
    errors: mpsc::Receiver<String>,
    send_error: mpsc::Sender<String>,
    sample: Instant,
    last_frame: Instant,
    polling: bool,
    player: Option<Player>,
    muted: bool,
    filter: String,
    clip: V,
    loading: Option<tokio::task::AbortHandle>,
    selected: BTreeSet<i64>,
    editing: Option<(i64, String)>,
    confirm: bool,
    note: Field,
    group: bool,
    name: Field,
    address: Field,
    start: Field,
    end: Field,
    days: BTreeSet<u8>,
    device_page: devices::DevicePage,
    quality: [u64; 4],
    mode: String,
    nodes: Vec<monitor_storage::RemoteNode>,
}

impl Data {
    pub(super) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let (send_error, errors) = mpsc::channel();
        Self {
            people: Default::default(),
            timeline: Default::default(),
            legacy: false,
            person_name: field("输入姓名，留空清除备注", "", w, cx),
            marks: vec![],
            generation: 0,
            busy: false,
            notice: String::new(),
            error: String::new(),
            cameras: V::Null,
            capture: V::Null,
            stats: V::Null,
            visits: V::Null,
            report: V::Null,
            clips: V::Null,
            catalog: Default::default(),

            stream: String::new(),
            audio_url: String::new(),
            live: None,
            audio: None,
            frames: watch::channel(None).1,
            hardware: watch::channel(false).1,
            displayed: (Instant::now(), 0, 0.),
            image: None,
            errors,
            send_error,
            sample: Instant::now(),
            last_frame: Instant::now(),
            polling: false,
            player: None,
            muted: false,
            filter: String::new(),
            clip: V::Null,
            loading: None,
            selected: BTreeSet::new(),
            editing: None,
            confirm: false,
            note: field("备注", "", w, cx),
            group: false,
            name: field("电脑名称", "", w, cx),
            address: field("HTTPS 地址或 IP:端口", "", w, cx),
            start: field("HH:MM", "00:00", w, cx),
            end: field("HH:MM", "23:59", w, cx),
            days: BTreeSet::new(),
            device_page: devices::DevicePage::Capture,
            quality: [1920, 1080, 30, 4000000],
            mode: String::new(),
            nodes: vec![],
        }
    }

    fn stop(&mut self, cx: &mut Cx) {
        self.audio = None;
        self.live = None;
        if let Some(job) = self.loading.take() {
            job.abort();
        }
        self.player = None;
        self.frames = watch::channel(None).1;
        (self.send_error, self.errors) = mpsc::channel();
        if let Some(old) = self.image.take() {
            cx.defer(move |cx| cx.drop_image(old, None));
        }
    }
    fn video(&self, panel: &Panel, cx: &Cx, empty: &str) -> Div {
        let box_view = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(if self.image.is_some() {
                0x101621
            } else {
                SURFACE
            }))
            .rounded_lg()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        if let Some(frame) = &self.image {
            box_view.child(panel.zoom_image(frame.clone(), cx))
        } else {
            box_view.child(super::design::empty(
                if self.stream.is_empty() {
                    "film"
                } else {
                    "video-off"
                },
                empty.to_owned(),
            ))
        }
    }
}

impl Panel {
    pub(super) fn open_camera_settings(&mut self, cx: &mut Cx) {
        self.workspace.data.device_page = devices::DevicePage::Capture;
        self.select(Page::Devices, cx);
    }
    pub(super) fn select(&mut self, page: Page, cx: &mut Cx) {
        let workspace = &mut self.workspace;
        workspace.page.set(page);
        let d = &mut workspace.data;
        d.stop(cx);
        d.generation += 1;
        d.notice.clear();
        d.error.clear();
        d.busy = false;
        d.polling = false;
        self.zoom = Default::default();
        d.stream.clear();
        d.clip = V::Null;
        let settings = workspace.api.settings.read().unwrap().clone();
        match page {
            Page::Local => {}
            Page::People => self.refresh_people(cx),
            Page::System => {
                workspace.endpoints = None;
                let query = cx.background_executor().spawn(async move {
                    monitor_media::connection_endpoints(&settings.bind_address)
                });
                cx.spawn(async move |this, cx| {
                    let endpoints = query.await;
                    let _ = this.update(cx, |p, cx| {
                        p.workspace.endpoints = Some(endpoints);
                        cx.notify()
                    });
                })
                .detach();
            }
            Page::Monitor | Page::Devices => {
                d.cameras = V::Null;
                d.capture = V::Null;
                d.stats = V::Null;
                d.nodes = settings.remote_nodes;
                d.mode = match settings.recording_mode {
                    monitor_storage::RecordingMode::Off => "off",
                    monitor_storage::RecordingMode::Continuous => "continuous",
                    monitor_storage::RecordingMode::Schedule => "schedule",
                }
                .into();
                d.days = settings.recording_schedule.days.iter().copied().collect();
                d.quality = [
                    settings.width.into(),
                    settings.height.into(),
                    settings.fps.into(),
                    settings.bitrate.into(),
                ];
                if page == Page::Devices {
                    let schedule = settings.recording_schedule;
                    let a = d.start.clone();
                    let b = d.end.clone();
                    let window = cx.active_window();
                    if let Some(window) = window {
                        cx.defer(move |cx| {
                            let _ = window.update(cx, |_, w, cx| {
                                a.update(cx, |s, cx| s.set_value(schedule.start, w, cx));
                                b.update(cx, |s, cx| s.set_value(schedule.end, w, cx));
                            });
                        });
                    }
                }
                self.load_cameras(cx);
            }
            Page::History => {
                d.selected.clear();
                d.editing = None;
                d.confirm = false;
                d.report = V::Null;
                self.refresh_timeline(cx);
                self.fetch("/api/visits?limit=1000", cx, |p, v, _| {
                    p.workspace.data.visits = v
                });
            }
            Page::Recordings => {
                d.clips = V::Null;
                d.catalog = Default::default();
                self.fetch("/api/recordings", cx, |p, v, _| {
                    let d = &mut p.workspace.data;
                    d.catalog = recordings::Catalog::new(&v);
                    if !d.catalog.devices.contains_key(&d.filter) {
                        d.filter.clear();
                    }
                    d.clips = v;
                });
            }
        }
        cx.notify();
    }

    fn fetch(
        &mut self,
        path: &str,
        cx: &mut Cx,
        done: impl FnOnce(&mut Panel, V, &mut Cx) + 'static,
    ) {
        self.request("GET", path, V::Null, cx, done);
    }

    fn request(
        &mut self,
        method: &'static str,
        path: &str,
        payload: V,
        cx: &mut Cx,
        done: impl FnOnce(&mut Panel, V, &mut Cx) + 'static,
    ) {
        let d = &mut self.workspace.data;
        if d.busy {
            return;
        }
        d.busy = true;
        d.error.clear();
        d.notice.clear();
        let generation = d.generation;
        let uri = path.to_owned();
        let api = self.workspace.api.clone();
        let task = api
            .handle
            .clone()
            .spawn(async move { api.request(method, &uri, payload).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |p, cx| {
                let data = &mut p.workspace.data;
                if data.generation != generation {
                    return;
                }
                data.busy = false;
                match result {
                    Ok(v) => {
                        if method != "GET" {
                            data.notice = "已保存".into();
                        }
                        done(p, v, cx)
                    }
                    Err(err) => data.error = format!("{err:#}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_cameras(&mut self, cx: &mut Cx) {
        self.fetch("/api/cameras", cx, |p, v, cx| {
            let d = &mut p.workspace.data;
            d.cameras = v;
            let chosen = p
                .workspace
                .api
                .settings
                .read()
                .unwrap()
                .selected_camera_key
                .clone();
            if chosen.starts_with("remote:") && d.cameras["selected_id"] != chosen {
                d.error = "所选远程设备离线，请选择其他摄像头".into();
                return;
            }
            let devices = list(&d.cameras["cameras"]);
            let selected = devices
                .iter()
                .find(|c| c["id"] == d.cameras["selected_id"] && c["online"] == true);
            d.stream = selected
                .map(|c| text(&c["stream_url"]))
                .unwrap_or("/stream")
                .into();
            d.audio_url = selected
                .map(|c| text(&c["audio_url"]))
                .unwrap_or("/api/audio/pcm")
                .into();
            d.sample = Instant::now() - Duration::from_secs(10);
            if p.workspace.page.get() == Page::Monitor {
                p.start_live(cx);
            }
            p.fetch("/api/selected_capture_info", cx, |p, v, _| {
                let d = &mut p.workspace.data;
                for (i, key) in [
                    "requested_width",
                    "requested_height",
                    "target_fps",
                    "requested_bitrate",
                ]
                .iter()
                .enumerate()
                {
                    if let Some(n) = v[*key].as_u64() {
                        d.quality[i] = n;
                    }
                }
                d.capture = v;
            });
        });
    }

    fn start_live(&mut self, cx: &mut Cx) {
        self.zoom = Default::default();
        let d = &mut self.workspace.data;
        if !visible() || d.stream.is_empty() {
            return;
        }
        d.stop(cx);
        let (tx, rx) = watch::channel(None);
        d.frames = rx;
        let (active, hardware) = watch::channel(false);
        d.hardware = hardware;
        d.displayed = (Instant::now(), 0, 0.);
        d.last_frame = Instant::now();
        let api = self.workspace.api.clone();
        let path = d.stream.clone();
        let error = d.send_error.clone();
        d.live = Some(Worker(api.handle.clone().spawn(async move {
            if path == "/stream"
                && let Some((hub, runtime)) = &api.local
            {
                let (_guard, mut native) = hub.subscribe_native(runtime.clone());
                while let Some(frame) = native.recv().await {
                    if let Ok(image) = super::native_image(frame) {
                        tx.send_replace(Some(image));
                    }
                }
                return;
            }
            let node = path
                .strip_prefix("/api/remote_stream/")
                .and_then(|id| id.parse::<usize>().ok())
                .and_then(|i| api.settings.read().ok()?.remote_nodes.get(i).cloned());
            if let Some(node) = node {
                if let Err(error) = super::decoder::play(node, &tx, &active).await {
                    tracing::warn!(%error,"H.264 playback unavailable, using MJPEG");
                    #[cfg(debug_assertions)]
                    eprintln!("H.264 fallback: {error:#}");
                }
                active.send_replace(false);
            }
            if let Err(e) = api.video(&path, tx).await {
                let _ = error.send(format!("视频连接失败：{e:#}"));
            }
        })));
    }

    fn sound(&mut self) {
        let d = &mut self.workspace.data;
        if d.audio.take().is_some() || d.audio_url.is_empty() {
            return;
        }
        d.error.clear();
        let api = self.workspace.api.clone();
        let path = d.audio_url.clone();
        let error = d.send_error.clone();
        d.audio = Some(Worker(api.handle.clone().spawn(async move {
            if let Err(e) = api.audio(&path).await {
                let _ = error.send(format!("声音不可用：{e:#}"));
            }
        })));
    }

    pub(super) fn tick(&mut self, cx: &mut Cx) {
        let page = self.workspace.page.get();
        let d = &mut self.workspace.data;
        if !visible() {
            if d.live.is_some() || d.player.is_some() || d.loading.is_some() {
                d.stop(cx);
                d.clip = V::Null;
                cx.notify();
            }
            return;
        }
        if page == Page::Monitor && d.live.is_none() && !d.stream.is_empty() {
            self.start_live(cx);
            return;
        }
        if let Ok(err) = d.errors.try_recv() {
            d.error = err;
            if d.audio.as_ref().is_some_and(|h| h.0.is_finished()) {
                d.audio = None;
            }
            cx.notify();
        }
        if d.audio
            .as_ref()
            .is_some_and(|worker| worker.0.is_finished())
        {
            d.audio = None;
            cx.notify();
        }
        if d.frames.has_changed().unwrap_or(false) {
            let frame = d.frames.borrow_and_update().clone();
            if let Some(old) = std::mem::replace(&mut d.image, frame) {
                cx.drop_image(old, None);
            }
            d.last_frame = Instant::now();
            if d.displayed.1 == 0 {
                d.displayed.0 = d.last_frame;
            }
            d.displayed.1 += 1;
            let elapsed = d.displayed.0.elapsed().as_secs_f64();
            if elapsed >= 1. {
                d.displayed = (d.last_frame, 1, (d.displayed.1 - 1) as f64 / elapsed);
            }
            if d.error.starts_with("视频连接失败") {
                d.error.clear();
            }
            cx.notify();
        }
        if d.player
            .as_mut()
            .is_some_and(|p| p.progress.has_changed().unwrap_or(false))
        {
            d.player.as_mut().unwrap().progress.mark_unchanged();
            cx.notify();
        }
        if page == Page::History && !d.legacy && d.timeline.due() { self.refresh_timeline(cx); return; }
        if page == Page::People && d.people.due() { self.refresh_people(cx); return; }
        if page != Page::Monitor {
            return;
        }
        if d.last_frame.elapsed() > Duration::from_secs(4) && d.image.is_some() {
            cx.drop_image(d.image.take().unwrap(), None);
            cx.notify();
        }
        if d.live.as_ref().is_some_and(|worker| worker.0.is_finished())
            && d.last_frame.elapsed() > Duration::from_secs(5)
        {
            self.start_live(cx);
            return;
        }
        if d.sample.elapsed() < Duration::from_secs(3) || d.polling || d.busy {
            return;
        }
        d.sample = Instant::now();
        d.polling = true;
        let generation = d.generation;
        let api = self.workspace.api.clone();
        let task = api.handle.clone().spawn(async move {
            tokio::join!(
                api.get("/api/selected_stats"),
                api.get("/api/selected_capture_info")
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |p, cx| {
                let d = &mut p.workspace.data;
                if generation != d.generation {
                    return;
                }
                d.polling = false;
                if let Ok((stats, capture)) = result {
                    if let Ok(v) = stats {
                        d.stats = v;
                    }
                    if let Ok(v) = capture {
                        d.capture = v;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn native_view(&self, window: &mut Window, cx: &mut Cx) -> Div {
        let d = &self.workspace.data;
        let content = match self.workspace.page.get() {
            Page::People => self.people(window, cx),
            Page::Monitor => self.monitor(window, cx),
            Page::History => self.history(window, cx),
            Page::Devices => self.devices(window, cx),
            Page::Recordings => self.recordings(window, cx),
            _ => unreachable!(),
        };
        column()
            .flex_1()
            .p_4()
            .when(!d.error.is_empty(), |v| {
                v.child(div().text_color(rgb(RED)).truncate().child(d.error.clone()))
            })
            .when(d.busy || !d.notice.is_empty(), |v| {
                v.child(hint(if d.busy {
                    "正在处理…".into()
                } else {
                    d.notice.clone()
                }))
            })
            .child(content)
    }

    fn cameras(&self, cx: &Cx) -> Div {
        let d = &self.workspace.data;
        let mut view = column().flex_none();
        for (i, device) in list(&d.cameras["cameras"]).iter().enumerate() {
            let id = device["id"].clone();
            let name = text(&device["name"]).to_owned();
            if device["online"] != true {
                view = view.child(hint(format!("{name} · 离线")));
                continue;
            }
            view = view.child(
                action(
                    cx,
                    format!("camera-{i}"),
                    name,
                    id == d.cameras["selected_id"],
                    move |p, _, cx| {
                        if p.workspace.data.busy {
                            return;
                        }
                        p.request(
                            "POST",
                            "/api/cameras",
                            json!({"camera_id":id}),
                            cx,
                            |p, _, cx| p.select(p.workspace.page.get(), cx),
                        );
                    },
                )
                .w_full()
                .overflow_hidden(),
            );
        }
        if !d.busy && list(&d.cameras["cameras"]).is_empty() {
            view = view.child(hint("暂无可用摄像头"));
        }
        view
    }

    fn live_people(&self, cx: &Cx) -> Div {
        let state = monitor_media::ai::host::state();
        let mut side = card().flex_none().child(section("activity", "当前画面"));
        let mut seen = BTreeSet::new();
        if !state.error.is_empty() {
            side = side.child(hint("人物检测暂不可用"));
        } else if state.people.is_empty() {
            side = side.child(hint("当前未检测到人物"));
        } else {
            for person in &state.people {
                let id = person.profile;
                if id > 0 && !seen.insert(id) {
                    continue;
                }
                let label = if let Some(name) = state.names.get(&id) {
                    format!("{name} · P{id}")
                } else if id > 0 {
                    format!("P{id}")
                } else {
                    format!("未分组 #{}", person.id)
                };
                side = side.child(row().flex_wrap().child(icon("users", 16.)).child(label));
            }
        }
        side.child(action(cx, "live-people", "智能分析", false, |p, _, cx| {
            p.select(Page::People, cx)
        }))
    }

    fn monitor(&self, window: &Window, cx: &Cx) -> Div {
        let d = &self.workspace.data;
        let info = &d.capture;
        let remote = d.stream.starts_with("/api/remote");
        let wide = window.viewport_size().width >= px(1080.);
        let cameras = list(&d.cameras["cameras"]);
        let online = cameras.iter().filter(|v| v["online"] == true).count();
        let name = cameras
            .iter()
            .find(|v| v["id"] == d.cameras["selected_id"])
            .map(|v| text(&v["name"]))
            .unwrap_or("等待选择摄像头");
        let sources = card()
            .flex_none()
            .child(
                row()
                    .justify_between()
                    .child(section("video", "视频源"))
                    .child(hint(format!("{online}/{} 在线", cameras.len()))),
            )
            .child(self.cameras(cx))
            .child(action(cx, "device", "设备设置", false, |p, _, cx| {
                p.open_camera_settings(cx)
            }));
        let controls = row()
            .flex_wrap()
            .child(action(
                cx,
                "sound",
                if d.audio.is_some() {
                    "关闭声音"
                } else {
                    "开启声音"
                },
                d.audio.is_some(),
                |p, _, _| p.sound(),
            ))
            .child(self.zoom_controls(cx))
            .child(div().flex_1())
            .when(!remote && !d.stream.is_empty(), |bar| {
                bar.children(self.modes(cx, text(&info["recording_mode"])))
            })
            .when(remote, |bar| bar.child(hint("远程录像仅供查看")));
        let codec = if *d.hardware.borrow() {
            "H.264 GPU · 1920 × 1080"
        } else if !remote && d.image.is_some() {
            "本机直连"
        } else if d.image.is_some() {
            "MJPEG"
        } else {
            "连接中"
        };
        let screen = card()
            .flex_1()
            .p_3()
            .child(
                row()
                    .flex_none()
                    .child(badge(if remote { "远程" } else { "本机" }, ACCENT))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.to_owned()),
                    )
                    .child(if info["recording_active"] == true {
                        badge("正在录像", RED)
                    } else {
                        badge("未在录像", MUTED)
                    }),
            )
            .child(d.video(self, cx, "正在等待摄像头画面…"))
            .child(
                row()
                    .flex_wrap()
                    .child(icon("activity", 16.).text_color(rgb(ACCENT)))
                    .child(hint(codec))
                    .child(div().flex_1())
                    .child(format!("{:.1} FPS", d.displayed.2))
                    .when(d.displayed.2 > 0., |v| {
                        v.child(hint(format!("  {:.1} ms", 1000. / d.displayed.2)))
                    }),
            )
            .child(controls.border_t_1().border_color(rgb(LINE)).pt_3());
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .when(!window.is_fullscreen(), |v| {
                v.child(
                    column()
                        .w(px(if wide { 254. } else { 212. }))
                        .flex_none()
                        .id("live-side")
                        .overflow_y_scroll()
                        .child(sources)
                        .when(d.stream == "/stream" && monitor_media::ai::host::enabled(), |v| {
                            v.child(self.live_people(cx))
                        }),
                )
            })
            .child(screen)
    }
}

#[cfg(test)]
#[path = "fixture.rs"]
mod fixture;
