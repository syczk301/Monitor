//! Lucide Static 0.468.0. License included in the portable package.
use gpui::{prelude::*, *};
use std::borrow::Cow;

pub(super) const BG: u32 = 0xf3f6fb;
pub(super) const SURFACE: u32 = 0xffffff;
pub(super) const LINE: u32 = 0xdbe3ef;
pub(super) const CONTROL: u32 = 0xf6f8fc;
pub(super) const HOVER: u32 = 0xe7eef9;
pub(super) const SELECTED: u32 = 0xe5efff;
pub(super) const ACCENT: u32 = 0x205ab8;
pub(super) const TEXT: u32 = 0x182842;

pub(crate) struct Assets;
macro_rules! icons {
    ($($name:literal),*) => {
        const ICONS:&[(&str,&[u8])]=&[$(($name, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../assets/lucide/",$name,".svg")))),*];
    }
}
icons!(
    "scan-line",
    "cctv",
    "monitor-play",
    "history",
    "film",
    "panels-top-left",
    "settings-2",
    "maximize",
    "minimize",
    "refresh-cw",
    "folder-open",
    "circle-stop",
    "calendar-clock",
    "circle-dot",
    "activity",
    "timer",
    "gauge",
    "users",
    "audio-lines",
    "monitor",
    "network",
    "server",
    "hard-drive",
    "power",
    "download",
    "copy",
    "video",
    "video-off",
    "radio",
    "volume-2",
    "volume-x",
    "zoom-in",
    "zoom-out",
    "play",
    "pause",
    "rotate-ccw",
    "rotate-cw",
    "trash-2",
    "calendar-days",
    "laptop",
    "camera",
    "clock-3",
    "check",
    "chevron-right",
    "sliders-horizontal",
    "layout-grid",
    "expand",
    "shrink",
    "circle-help",
    "file-video",
    "shield-check",
    "square",
    "arrow-up-right"
);
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, data)| Cow::Borrowed(*data)))
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(n, _)| n.starts_with(path))
            .map(|(n, _)| SharedString::from(*n))
            .collect())
    }
}
pub(super) fn icon(name: &'static str, side: f32) -> Svg {
    svg()
        .path(name)
        .size(px(side))
        .flex_none()
        .text_color(rgb(super::MUTED))
}
pub(super) fn badge(label: &'static str, color: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(rgba((color << 8) | 0x18))
        .text_color(rgb(color))
        .text_xs()
        .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
        .child(label)
}
pub(super) fn tool() -> Div {
    tool_base().hover(|s| s.bg(rgb(HOVER)))
}
pub(super) fn tool_base() -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(SURFACE))
        .px_3()
        .h(px(34.))
        .cursor_pointer()
}
pub(super) fn empty(symbol: &'static str, message: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .text_color(rgb(super::MUTED))
        .child(
            div()
                .size(px(54.))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(SELECTED))
                .rounded_full()
                .child(icon(symbol, 25.).text_color(rgb(ACCENT))),
        )
        .child(message.into())
}
pub(super) fn section(symbol: &'static str, label: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .font_weight(FontWeight::SEMIBOLD)
        .child(icon(symbol, 17.).text_color(rgb(ACCENT)))
        .child(label.into())
}
pub(super) fn command_icon(label: &str) -> Option<&'static str> {
    Some(match label {
        "录像目录" => "folder-open",
        "定时录像" => "calendar-clock",
        "关闭录像" => "circle-stop",
        "持续录像" => "circle-dot",
        "播放" => "play",
        "暂停" => "pause",
        "静音" | "关闭声音" => "volume-x",
        "恢复声音" | "开启声音" => "volume-2",
        "另存为" => "download",
        "停止" => "square",
        "−10 秒" => "rotate-ccw",
        "+10 秒" => "rotate-cw",
        "检查更新" => "refresh-cw",
        "保存时段" => "calendar-clock",
        "设备设置" => "sliders-horizontal",
        "运行状态" => "activity",
        "配置摄像头" => "camera",
        "保存远程电脑" => "network",
        "应用采集设置" => "sliders-horizontal",
        "全选" => "check",
        "日报" | "周报" => "calendar-days",
        "全部设备" => "layout-grid",
        _ if label.starts_with("删除选中") => "trash-2",
        _ => return None,
    })
}
