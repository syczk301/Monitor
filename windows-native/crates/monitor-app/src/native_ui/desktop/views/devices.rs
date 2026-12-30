use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DevicePage {
    Capture,
    Schedule,
    Remote,
}

impl Panel {
    pub(super) fn modes(&self, cx: &Cx, current: &str) -> Vec<Stateful<Div>> {
        [
            ("off", "关闭录像"),
            ("continuous", "持续录像"),
            ("schedule", "定时录像"),
        ]
        .into_iter()
        .map(|(mode, label)| {
            action(cx, mode, label, current == mode, move |p, _, cx| {
                p.request(
                    "POST",
                    "/api/recording_mode",
                    json!({"mode":mode}),
                    cx,
                    move |p, v, _| {
                        p.workspace.data.mode = mode.into();
                        if p.workspace.page.get() == Page::Monitor {
                            p.workspace.data.capture = v;
                        }
                    },
                );
            })
        })
        .collect()
    }

    pub(super) fn devices(&self, window: &Window, cx: &Cx) -> Div {
        let d = &self.workspace.data;
        let wide = window.viewport_size().width >= px(980.);
        let sources = card()
            .flex_none()
            .w(px(if wide { 272. } else { 216. }))
            .child(section("camera", "摄像头"))
            .child(self.cameras(cx));
        let mut camera = card()
            .flex_1()
            .child(section("sliders-horizontal", "录像与预览"));
        for (idx, label, options) in [
            (
                0,
                "录像分辨率",
                vec![
                    (640, 480),
                    (1280, 720),
                    (1920, 1080),
                    (2560, 1440),
                    (3840, 2160),
                ],
            ),
            (2, "预览上限 · FPS", vec![(5, 0), (15, 0), (30, 0)]),
            (
                3,
                "录像码率 · Mbps",
                vec![(2000000, 0), (4000000, 0), (8000000, 0)],
            ),
        ] {
            let mut choices = row().flex_wrap();
            for (value, height) in options {
                let caption = match idx {
                    0 => format!("{value}×{height}"),
                    3 => format!("{}", value / 1000000),
                    _ => value.to_string(),
                };
                choices = choices.child(action(
                    cx,
                    format!("q-{idx}-{value}"),
                    caption,
                    d.quality[idx] == value,
                    move |p, _, _| {
                        let q = &mut p.workspace.data.quality;
                        q[idx] = value;
                        if idx == 0 {
                            q[1] = height;
                        }
                    },
                ));
            }
            camera = camera.child(
                div()
                    .flex()
                    .gap_3()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        hint(label)
                            .w(px(if wide { 114. } else { 96. }))
                            .flex_none()
                            .pt_2(),
                    )
                    .child(choices.flex_1().min_w_0()),
            );
        }
        camera = camera.child(action(
            cx,
            "apply-camera",
            "应用采集设置",
            true,
            |p, _, cx| {
                let [width, height, fps, bitrate] = p.workspace.data.quality;
                if p.workspace.data.capture.is_null() {
                    p.workspace.data.error = "请先选择可用摄像头".into();
                    return;
                }
                let expected = p.workspace.data.cameras["selected_id"].clone();
                let current = p
                    .workspace
                    .api
                    .settings
                    .read()
                    .unwrap()
                    .selected_camera_key
                    .clone();
                if !current.is_empty() && expected != current {
                    p.workspace.data.error = "设备已切换，请先刷新".into();
                    return;
                }
                p.request(
                    "POST",
                    "/api/camera_settings",
                    json!({ "width":width,"height":height,"fps":fps,"bitrate":bitrate }),
                    cx,
                    |p, v, _| p.workspace.data.capture = v,
                );
            },
        ));
        let mut weekdays = row().flex_wrap();
        for (n, label) in ["一", "二", "三", "四", "五", "六", "日"]
            .into_iter()
            .enumerate()
        {
            let day = (n + 1) as u8;
            weekdays = weekdays.child(
                action(
                    cx,
                    format!("day-{n}"),
                    label,
                    d.days.contains(&day),
                    move |p, _, _| {
                        let days = &mut p.workspace.data.days;
                        if !days.insert(day) {
                            days.remove(&day);
                        }
                    },
                )
                .px_2(),
            );
        }
        let plan = card()
            .flex_none()
            .gap_3()
            .child(
                row()
                    .child(section("calendar-clock", "本机录像计划"))
                    .child(div().flex_1())
                    .child(hint("切换模式立即保存")),
            )
            .child(row().flex_wrap().children(self.modes(cx, &d.mode)))
            .child(
                row()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(section("clock-3", "录像时段"))
                    .child(div().flex_1())
                    .child(hint("24 小时制，可跨午夜")),
            )
            .child(
                row()
                    .child(div().flex_1().child(Input::new(&d.start)))
                    .child("至")
                    .child(div().flex_1().child(Input::new(&d.end))),
            )
            .child(
                row()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(section("calendar-days", "重复日期"))
                    .child(div().flex_1())
                    .child(hint("不勾选星期表示每天录制")),
            )
            .child(weekdays)
            .child(action(
                cx,
                "schedule-save",
                "保存时段",
                true,
                |p, _, cx| {
                    let d = &p.workspace.data;
                    let start = d.start.read(cx).value().to_string();
                    let end = d.end.read(cx).value().to_string();
                    if [&start, &end].iter().any(|v| {
                        v.len() != 5
                            || monitor_storage::RecordingSchedule::parse_minutes(v).is_none()
                    }) {
                        p.workspace.data.error = "时间格式应为 HH:MM".into();
                        return;
                    }
                    p.request(
                        "POST",
                        "/api/recording_schedule",
                        json!({"start":start,"end":end,"days":d.days}),
                        cx,
                        |_, _, _| {},
                    );
                },
            ));
        let mut remote = card()
            .flex_1()
            .child(section("network", "远程电脑"))
            .child(hint("选择已有地址可更新名称"));
        for (i, node) in d.nodes.iter().enumerate() {
            let node = node.clone();
            remote = remote.child(
                action(
                    cx,
                    format!("node-{i}"),
                    format!("{}  ·  {}", node.name, node.address),
                    false,
                    move |p, w, cx| {
                        let d = &p.workspace.data;
                        d.name
                            .update(cx, |v, cx| v.set_value(node.name.clone(), w, cx));
                        d.address
                            .update(cx, |v, cx| v.set_value(node.address.clone(), w, cx));
                    },
                )
                .w_full()
                .overflow_hidden(),
            );
        }
        if d.nodes.is_empty() {
            remote = remote.child(empty("network", "还没有远程电脑").py_4());
        }
        let form = card()
            .flex_1()
            .child(section("laptop", "连接信息"))
            .child(hint("电脑名称"))
            .child(Input::new(&d.name))
            .child(hint("HTTPS 地址"))
            .child(Input::new(&d.address))
            .child(action(
                cx,
                "save-node",
                "保存远程电脑",
                true,
                |p, _, cx| {
                    let d = &p.workspace.data;
                    let name = d.name.read(cx).value().to_string();
                    let address = d.address.read(cx).value().to_string();
                    p.request(
                        "POST",
                        "/api/remote_nodes",
                        json!({"name":name,"address":address}),
                        cx,
                        |p, _, cx| p.select(Page::Devices, cx),
                    );
                },
            ));
        let mut tabs = row().flex_none();
        for (mode, id, label) in [
            (DevicePage::Capture, "capture-tab", "摄像头设置"),
            (DevicePage::Schedule, "schedule-tab", "录像计划"),
            (DevicePage::Remote, "remote-tab", "远程电脑"),
        ] {
            tabs = tabs.child(action(
                cx,
                id,
                label,
                mode == d.device_page,
                move |p, _, _| p.workspace.data.device_page = mode,
            ));
        }
        let content = div().flex().items_start().gap_4().w_full().flex_none();
        let content = match d.device_page {
            DevicePage::Capture => content.child(sources).child(camera),
            DevicePage::Schedule => content.child(plan.w_full().max_w(px(760.))),
            DevicePage::Remote => content.child(remote).child(form),
        };
        column().flex_1().child(tabs).child(
            div()
                .id(("device-scroll", d.device_page as usize))
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .child(content),
        )
    }
}
