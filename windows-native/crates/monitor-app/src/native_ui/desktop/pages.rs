use super::{MUTED, Panel, RED, button, design::*};
use super::{
    api::Api,
    views::{Data, card, column, hint, row},
};
use crate::native_ui::{
    CMD_EXIT, CMD_RECORDINGS, CMD_REPAIR_STARTUP, CMD_STATUS, CMD_TOGGLE_STARTUP, CMD_UPDATE,
    handle_command,
};
use gpui::{prelude::*, *};
use monitor_media::ConnectionEndpoint;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Local,
    Monitor,
    People,
    History,
    Recordings,
    Devices,
    System,
}

impl Page {
    const TABS: [(Self, &'static str, &'static str); 6] = [
        (Self::Local, "本机预览", "video"),
        (Self::Monitor, "监控台", "monitor-play"),
        (Self::People, "智能分析", "users"),
        (Self::Recordings, "录像回放", "film"),
        (Self::Devices, "设备管理", "panels-top-left"),
        (Self::System, "系统设置", "settings-2"),
    ];
}

pub(super) fn fullscreen(window: &Window) -> impl IntoElement + use<> {
    let full = window.is_fullscreen();
    tool()
        .flex_none()
        .when(!full && window.viewport_size().width < px(1050.), |v| {
            v.px_0().gap_1().text_xs()
        })
        .id("full")
        .child(icon(if full { "minimize" } else { "maximize" }, 15.))
        .child(if full { "退出全屏" } else { "全屏" })
        .on_click(|_, w, _| w.toggle_fullscreen())
}

pub(super) struct Workspace {
    pub page: Rc<Cell<Page>>,
    pub data: Data,
    pub api: Api,
    pub endpoints: Option<Vec<ConnectionEndpoint>>,
    url: String,
}
impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Panel>, url: String, api: Api) -> Self {
        Self {
            page: Rc::new(Cell::new(Page::Local)),
            data: Data::new(window, cx),
            api,
            endpoints: None,
            url,
        }
    }

    pub fn navigation(&self, window: &Window, cx: &mut Context<Panel>) -> Div {
        let wide = window.viewport_size().width >= px(1050.);
        let current = self.page.get();
        let media = matches!(current, Page::Local | Page::Monitor | Page::Recordings);
        let short = window.viewport_size().height < px(655.);
        let mut bar = column()
            .w(px(if wide { 154. } else { 76. }))
            .h_full()
            .flex_none()
            .p(px(if wide { 12. } else { 6. }))
            .gap(px(if short { 3. } else { 6. }))
            .bg(rgb(SURFACE))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_none()
                    .h(px(if short { 46. } else { 64. }))
                    .justify_center()
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(0x2865d9))
                            .child(icon("cctv", 22.).text_color(rgb(0xffffff))),
                    )
                    .when(wide, |v| {
                        v.child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .child("智能监控"),
                        )
                    }),
            );
        for (page, label, symbol) in Page::TABS {
            let active = current == page;
            let color = if active { ACCENT } else { MUTED };
            bar = bar.child(
                row()
                    .id(label)
                    .h(px(if wide {
                        44.
                    } else if short {
                        44.
                    } else {
                        58.
                    }))
                    .flex_none()
                    .cursor_pointer()
                    .rounded_lg()
                    .when(wide, |v| v.px_3().gap_3())
                    .when(!wide, |v| v.flex_col().justify_center().gap_1().text_xs())
                    .text_color(rgb(color))
                    .when(active, |v| {
                        v.font_weight(FontWeight::SEMIBOLD).bg(rgb(0xe8f0ff))
                    })
                    .when(!active, |v| {
                        v.hover(|s| s.bg(rgb(CONTROL)).text_color(rgb(TEXT)))
                    })
                    .child(icon(symbol, 19.).text_color(rgb(color)))
                    .child(label)
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        if !active {
                            panel.select(page, cx)
                        }
                    })),
            );
        }
        bar.child(div().flex_1())
            .when(current != Page::Local, |bar| {
                bar.child(
                    tool()
                        .flex_none()
                        .when(!wide, |v| v.px_0().gap_1().text_xs())
                        .id("reload")
                        .child(icon("refresh-cw", 15.))
                        .child("刷新")
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.select(panel.workspace.page.get(), cx)
                        })),
                )
            })
            .when(media, |bar| bar.child(fullscreen(window)))
    }

    pub fn system(&self, window: &Window, cx: &mut Context<Panel>) -> impl IntoElement + use<> {
        let mut addresses = vec![("本机服务", self.url.clone())];
        if let Some(endpoints) = &self.endpoints {
            for endpoint in endpoints {
                addresses.push((endpoint.mode, endpoint.url.clone()));
            }
        }
        let startup = crate::startup::menu_label();
        let settings = self.api.settings.read().unwrap().clone();
        let mut network = card().flex_none().child(section("network", "服务与连接"));
        for (index, (label, url)) in addresses.into_iter().enumerate() {
            network = network.child(
                row()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        column().gap_1().flex_1().child(hint(label)).child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(url.clone()),
                        ),
                    )
                    .child(
                        tool()
                            .id(("copy", index))
                            .child(icon("copy", 14.))
                            .child("复制地址")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                            }),
                    ),
            );
        }
        if self.endpoints.as_ref().is_none_or(Vec::is_empty) {
            network = network.child(hint(if self.endpoints.is_none() {
                "正在检测网络适配器…"
            } else {
                "未检测到可用的 ZeroTier 或 Tailscale 地址"
            }));
        }
        let schedule = settings.recording_schedule;
        let storage = card()
            .flex_none()
            .child(section("hard-drive", "录像存储"))
            .child(
                row().child(icon("folder-open", 18.)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(settings.recording_root.display().to_string()),
                ),
            )
            .child(
                row()
                    .gap_4()
                    .child(hint(format!("保留 {} 天", settings.retention_days)))
                    .child(hint(format!(
                        "定时时段  {} – {}",
                        schedule.start, schedule.end
                    ))),
            )
            .child(
                row()
                    .flex_wrap()
                    .child(button("录像目录", false, || {
                        handle_command(CMD_RECORDINGS)
                    }))
                    .child(
                        tool()
                            .id("device-link")
                            .child(icon("sliders-horizontal", 15.))
                            .child("配置摄像头")
                            .on_click(
                                cx.listener(|panel, _, _, cx| panel.open_camera_settings(cx)),
                            ),
                    ),
            );
        let app = card()
            .flex_none()
            .child(section("settings-2", "应用管理"))
            .child(
                row()
                    .py_2()
                    .child(
                        div()
                            .size(px(44.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(SELECTED))
                            .child(icon("cctv", 26.).text_color(rgb(ACCENT))),
                    )
                    .child(
                        column()
                            .gap_1()
                            .child("Camera Monitor")
                            .child(hint(concat!("Windows   ·   v", env!("CARGO_PKG_VERSION")))),
                    ),
            )
            .child(
                row()
                    .flex_wrap()
                    .child(button("运行状态", false, || handle_command(CMD_STATUS)))
                    .child(button("检查更新", false, || handle_command(CMD_UPDATE))),
            )
            .child(
                section("power", startup)
                    .mt_2()
                    .pt_4()
                    .border_t_1()
                    .border_color(rgb(LINE)),
            )
            .child(
                row()
                    .flex_wrap()
                    .child(button(
                        if startup == "开机启动：已开启" {
                            "关闭开机启动"
                        } else {
                            "开启开机启动"
                        },
                        false,
                        || handle_command(CMD_TOGGLE_STARTUP),
                    ))
                    .child(button("修复启动路径", false, || {
                        handle_command(CMD_REPAIR_STARTUP)
                    })),
            );
        let exit = card()
            .flex_none()
            .child(section("circle-stop", "退出程序"))
            .child(hint(
                "关闭窗口会保留托盘服务。退出程序将停止本机录像和远程访问。",
            ))
            .child(
                tool()
                    .id("exit")
                    .text_color(rgb(RED))
                    .child("退出智能监控")
                    .on_click(|_, _, _| handle_command(CMD_EXIT)),
            );
        let narrow = window.viewport_size().width < px(900.);
        column()
            .id("system")
            .flex_1()
            .overflow_y_scroll()
            .p_4()
            .child(
                div()
                    .flex()
                    .gap_4()
                    .flex_none()
                    .when(narrow, |v| v.flex_col())
                    .child(
                        column()
                            .when(!narrow, |v| v.flex_1())
                            .flex_shrink_0()
                            .child(network)
                            .child(storage),
                    )
                    .child(
                        column()
                            .when(!narrow, |v| v.flex_1())
                            .flex_shrink_0()
                            .child(app)
                            .child(exit),
                    ),
            )
    }
}
