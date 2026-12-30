use super::super::player::Command;
use super::*;
use std::collections::BTreeMap;

// Index once per refresh. Playback repaints only the visible rows.
#[derive(Default)]
pub(super) struct Catalog {
    pub(super) devices: BTreeMap<String, String>,
    all: Vec<(usize, usize)>,
    by_device: BTreeMap<String, Vec<(usize, usize)>>,
}
impl Catalog {
    pub(super) fn new(groups: &V) -> Self {
        let mut result = Self::default();
        for (g, group) in list(groups).iter().enumerate() {
            for (i, item) in list(&group["items"]).iter().enumerate() {
                let id = text(&item["device_id"]);
                result
                    .devices
                    .entry(id.to_owned())
                    .or_insert_with(|| text(&item["device_name"]).to_owned());
                result.all.push((g, i));
                result
                    .by_device
                    .entry(id.to_owned())
                    .or_default()
                    .push((g, i));
            }
        }
        result
    }
    fn indices(&self, filter: &str) -> &[(usize, usize)] {
        if filter.is_empty() {
            &self.all
        } else {
            self.by_device
                .get(filter)
                .map(Vec::as_slice)
                .unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, json};
    #[test]
    fn device_filter_keeps_date_order() {
        let catalog = Catalog::new(
            &json!([{"items":[{"device_id":"local"},{"device_id":"remote:1"}]},{"items":[{"device_id":"local"}]}]),
        );
        assert_eq!(catalog.indices("local"), &[(0, 0), (1, 0)]);
        assert_eq!(catalog.indices("remote:1"), &[(0, 1)]);
        assert_eq!(catalog.indices("").len(), 3);
        assert!(catalog.indices("missing").is_empty());
    }
}
fn clock(seconds: f64) -> String {
    let t = seconds as u64;
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

impl Panel {
    pub(super) fn play_clip(&mut self, clip: V, cx: &mut Cx) {
        let d = &mut self.workspace.data;
        self.zoom = Default::default();
        d.stop(cx);
        d.error.clear();
        d.notice.clear();
        d.marks.clear();
        d.clip = clip.clone();
        let start = clip["start_seconds"].as_f64().unwrap_or(0.);
        d.muted = false;
        let api = self.workspace.api.clone();
        let (tx, rx) = watch::channel(None);
        d.frames = rx;
        let errors = d.send_error.clone();
        let id = text(&clip["relative_path"]).to_owned();
        let size = clip["size_bytes"].as_u64().unwrap_or(0);
        let job = api
            .handle
            .clone()
            .spawn(async move {
                let clip = api.clip(&id, size).await?;
                let marks = if id.starts_with("active:") && monitor_media::ai::host::path().exists() {
                    monitor_media::ai::marks(&monitor_media::ai::host::path(), &id).unwrap_or_default()
                } else { vec![] };
                Ok::<_,anyhow::Error>((clip,marks))
            });
        d.loading = Some(job.abort_handle());
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |p, cx| {
                if tx.is_closed() {
                    return;
                }
                let d = &mut p.workspace.data;
                d.loading = None;
                match result {
                    Ok(Ok(((path, temp), marks))) => {
                        d.marks = marks;
                        let player = Player::start(path,temp,tx,errors);
                        if start > 0. { let _ = player.commands.send(Command::Seek(start)); }
                        d.player = Some(player);
                    },
                    Ok(Err(e)) => d.error = format!("读取录像失败：{e:#}"),
                    Err(e) => d.error = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_clip(&mut self, cx: &mut Cx) {
        let api = self.workspace.api.clone();
        let clip = self.workspace.data.clip.clone();
        let id = text(&clip["relative_path"]).to_owned();
        let size = clip["size_bytes"].as_u64().unwrap_or(0);
        let name = std::path::Path::new(text(&clip["filename"]))
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("recording.mp4");
        let directory = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
            .join("Downloads");
        let prompt = cx.prompt_for_new_path(&directory, Some(name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = prompt.await else {
                return;
            };
            let _ = this.update(cx, |p, cx| {
                p.workspace.data.notice = "正在导出录像…".into();
                cx.notify()
            });
            let task = api.handle.clone().spawn(async move {
                let temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                api.copy_clip(&id, temp.path(), size).await?;
                temp.persist_noclobber(&path)?;
                Ok::<_, anyhow::Error>(path)
            });
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |p, cx| {
                let d = &mut p.workspace.data;
                d.notice.clear();
                match result {
                    Ok(path) => d.notice = format!("已导出到 {}", path.display()),
                    Err(e) => d.error = format!("导出失败：{e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn recordings(&self, window: &Window, cx: &Cx) -> Div {
        let d = &self.workspace.data;
        let indices = d.catalog.indices(&d.filter);
        let count = indices.len();
        let entries = uniform_list(
            SharedString::from(format!("clips-{}", d.filter)),
            count,
            cx.processor(|p, range: std::ops::Range<usize>, _, cx| {
                let d = &p.workspace.data;
                let indices = d.catalog.indices(&d.filter);
                range
                    .filter_map(|index| {
                        let &(group, entry) = indices.get(index)?;
                        let group = &d.clips[group];
                        let clip = group["items"][entry].clone();
                        let active = clip["relative_path"] == d.clip["relative_path"];
                        let caption = format!(
                            "{}  ·  {}  ·  {:.1} MB",
                            text(&group["day"]),
                            text(&clip["device_name"]),
                            clip["size_bytes"].as_u64().unwrap_or_default() as f64 / 1048576.
                        );
                        Some(
                            div().h(px(70.)).child(
                                action(
                                    cx,
                                    format!("clip-{index}"),
                                    text(&clip["filename"]).to_owned(),
                                    active,
                                    move |p, _, cx| p.play_clip(clip.clone(), cx),
                                )
                                .w_full()
                                .overflow_hidden()
                                .child(
                                    hint(caption).w_full().whitespace_nowrap().overflow_hidden(),
                                ),
                            ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        let mut filters = row().flex_wrap().flex_none().child(action(
            cx,
            "all-clips",
            "全部设备",
            d.filter.is_empty(),
            |p, _, _| p.workspace.data.filter.clear(),
        ));
        for (key, name) in &d.catalog.devices {
            let (key, name) = (key.clone(), name.clone());
            filters = filters.child(action(
                cx,
                format!("filter-{key}"),
                name,
                key == d.filter,
                move |p, _, cx| {
                    let d = &mut p.workspace.data;
                    if d.clip["device_id"] != key {
                        d.stop(cx);
                        d.clip = V::Null;
                    }
                    d.filter = key.clone();
                },
            ));
        }
        let side = card()
            .w(px(if window.viewport_size().width >= px(1080.) {
                318.
            } else {
                245.
            }))
            .flex_none()
            .child(section("film", format!("录像列表 · {count}")))
            .child(
                div()
                    .id("clip-filters")
                    .max_h(px(98.))
                    .overflow_y_scroll()
                    .child(filters),
            )
            .when(count == 0 && !d.busy, |v| {
                v.child(hint("该设备暂无可播放录像"))
            })
            .when(count > 0, |v| {
                v.child(div().flex_1().min_h_0().child(entries))
            });
        let compact = !window.is_fullscreen() && window.viewport_size().width < px(1050.);
        let mut video = card()
            .p_3()
            .flex_1()
            .min_w_0()
            .child(
                row()
                    .flex_none()
                    .child(icon("monitor-play", 18.).text_color(rgb(ACCENT)))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if d.clip.is_null() {
                                "录像回放".to_owned()
                            } else {
                                text(&d.clip["filename"]).to_owned()
                            }),
                    )
                    .when(!d.clip.is_null(), |bar| {
                        bar.when(!compact, |bar| bar.child(self.zoom_controls(cx)))
                            .child(action(cx, "save-as", "另存为", false, |p, _, cx| {
                                p.save_clip(cx)
                            }))
                            .child(action(cx, "stop", "停止", false, |p, _, cx| {
                                p.workspace.data.stop(cx);
                                p.workspace.data.clip = V::Null;
                            }))
                    }),
            )
            .child(d.video(
                self,
                cx,
                if d.clip.is_null() {
                    "从录像列表选择文件开始播放"
                } else if d.loading.is_some() {
                    "正在读取录像，远程文件需下载后播放…"
                } else {
                    "正在解码…"
                },
            ));
        if let Some(player) = &d.player {
            let progress = player.progress.borrow().clone();
            let seconds = progress.seconds;
            let duration = progress.duration;
            let seek = player.commands.clone();
            let track = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
            let measured = track.clone();
            video = video.child(
                div()
                    .id("timeline")
                    .relative()
                    .children(d.marks.iter().filter(|(a,_)| *a<duration).map(|(a,b)|{
                        div().absolute().top(px(1.)).h(px(4.)).rounded_sm().bg(rgb(0x0aa97f))
                            .left(relative((a/duration) as f32)).min_w(px(3.)).w(relative(((b.min(duration)-a)/duration).max(0.) as f32))
                    }))
                    .child(
                        canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .cursor_pointer()
                    .py_2()
                    .child(
                        div().h(px(6.)).bg(rgb(0xc8d5e9)).rounded_md().child(
                            div()
                                .h_full()
                                .w(relative((seconds / duration.max(0.01)).clamp(0., 1.) as f32))
                                .bg(rgb(ACCENT))
                                .rounded_md(),
                        ),
                    )
                    .on_click(move |event, _, _| {
                        let bounds = track.get();
                        let ratio = f32::from(event.position().x - bounds.origin.x)
                            / f32::from(bounds.size.width);
                        let _ = seek.send(Command::Seek(duration * ratio as f64));
                    }),
            );
            let send = |cmd| {
                let commands = player.commands.clone();
                move |_: &mut Panel, _: &mut Window, _: &mut Cx| {
                    let _ = commands.send(cmd);
                }
            };
            video = video.child(
                row()
                    .flex_wrap()
                    .child(action(
                        cx,
                        "play",
                        if progress.playing { "暂停" } else { "播放" },
                        true,
                        send(Command::Toggle),
                    ))
                    .child(action(
                        cx,
                        "back",
                        "−10 秒",
                        false,
                        send(Command::Seek(seconds - 10.)),
                    ))
                    .child(action(
                        cx,
                        "forward",
                        "+10 秒",
                        false,
                        send(Command::Seek(seconds + 10.)),
                    ))
                    .child(action(
                        cx,
                        "mute",
                        if d.muted { "恢复声音" } else { "静音" },
                        d.muted,
                        |p, _, _| {
                            let d = &mut p.workspace.data;
                            d.muted = !d.muted;
                            if let Some(player) = &d.player {
                                let _ = player.commands.send(Command::Mute(d.muted));
                            }
                        },
                    ))
                    .child(div().flex_1())
                    .child(hint(format!("{} / {}", clock(seconds), clock(duration))))
                    .when(compact, |bar| bar.child(self.zoom_controls(cx))),
            );
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(video)
            .when(!window.is_fullscreen() || d.clip.is_null(), |v| {
                v.child(side)
            })
    }
}
