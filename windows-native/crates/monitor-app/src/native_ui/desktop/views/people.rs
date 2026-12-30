use super::*;
use monitor_media::ai::profiles::{self, Change};
use monitor_media::ai::{self, host};
use std::sync::Arc;
#[derive(Default)]
pub(super) struct Browser {
    expanded: Option<(i64, usize)>,
    headers: std::collections::HashMap<i64, ai::GroupHeader>,
    confirm: Option<i64>,
    directory: bool,
    editing: Option<i64>,
    merge: Option<i64>,
    source: Option<i64>,
    split: Option<i64>,
    cards: Vec<(profiles::Profile, Option<Arc<RenderImage>>)>,
    saving: bool,
    profile: Option<i64>,
    day: i64,
    page: usize,
    total: usize,
    events: Vec<(ai::Event, Option<Arc<RenderImage>>, bool)>,
    last: Option<Instant>,
    request: u64,
}
impl Browser {
    #[cfg(test)]
    pub(super) fn fixture_expanded(&self, detail: Option<usize>, count: usize) -> bool {
        self.total == 4
            && self
                .headers
                .values()
                .any(|g| g.count == 14 && g.detail == detail)
            && self
                .events
                .iter()
                .filter(|(e, img, _)| e.profile == 36 && img.is_some() && e.end - e.start == 1000)
                .count()
                == count
    }
    #[cfg(test)]
    pub(super) fn fixture_ready(&self) -> bool {
        self.total == 1
            && self
                .events
                .first()
                .is_some_and(|(e, img, _)| img.is_some() && e.offset == 5.)
    }
    #[cfg(test)]
    pub(super) fn fixture_profiles(&self) -> Vec<(i64, String, usize)> {
        if !self.directory || self.saving {
            return vec![];
        }
        self.cards
            .iter()
            .map(|(p, _)| (p.id, p.name.clone(), p.events))
            .collect()
    }
    pub(super) fn due(&self) -> bool {
        self.last
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
    }
}
impl Panel {
    pub(super) fn refresh_people(&mut self, cx: &mut Cx) {
        let browser = &mut self.workspace.data.people;
        browser.last = Some(Instant::now());
        browser.request += 1;
        let req = browser.request;
        let day = ai::today(browser.day);
        let page = browser.page;
        let expanded = browser.expanded;
        let profile = browser.profile;
        let directory = browser.directory;
        let settings = self.workspace.api.settings.read().unwrap().clone();
        let job = cx.background_executor().spawn(async move {
            let mut headers = Default::default();
            let mut page = page;
            let (count, entries, profiles) = if directory {
                let (n, profiles) = profiles::directory(&host::path(), page)?;
                let cards = profiles
                    .into_iter()
                    .map(|v| {
                        let image = super::super::decode(&v.photo).ok();
                        (v, image)
                    })
                    .collect::<Vec<_>>();
                (n, vec![], cards)
            } else if profile.is_none() {
                let grouped = ai::grouped_events(&host::path(), &day, page, expanded)?;
                headers = grouped.headers;
                page = grouped.page;
                (grouped.count, grouped.events, vec![])
            } else {
                let (n, v) = ai::browse(&host::path(), &day, page, profile)?;
                (n, v, vec![])
            };
            let rows = entries
                .into_iter()
                .map(|event| {
                    let photo = super::super::decode(&event.photo).ok();
                    let ready = !event.clip.is_empty()
                        && monitor_storage::resolve_recording(&settings, &event.clip)
                            .is_ok_and(|p| p.is_file());
                    (event, photo, ready)
                })
                .collect::<Vec<_>>();
            Ok::<_, anyhow::Error>((count, rows, profiles, headers, page))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |p, cx| {
                let d = &mut p.workspace.data;
                let b = &mut d.people;
                if req != b.request {
                    return;
                }
                match result {
                    Ok((count, rows, profiles, headers, page)) => {
                        b.page = page;
                        b.expanded = rows.iter().find_map(|(e, _, _)| {
                            headers.get(&e.id)?.detail.map(|n| (e.profile, n))
                        });
                        b.headers = headers;
                        for (_, img) in b.cards.drain(..) {
                            if let Some(img) = img {
                                cx.drop_image(img, None);
                            }
                        }
                        b.cards = profiles;
                        b.total = count;
                        for (_, img, _) in b.events.drain(..) {
                            if let Some(img) = img {
                                cx.drop_image(img, None);
                            }
                        }
                        b.events = rows;
                    }
                    Err(e) => {
                        if p.workspace.page.get() == Page::People {
                            d.error = e.to_string();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn expand_events(&mut self, target: Option<(i64, usize)>, cx: &mut Cx) {
        let b = &mut self.workspace.data.people;
        b.expanded = target;
        b.confirm = None;
        b.split = None;
        self.refresh_people(cx);
    }
    fn browse(&mut self, day: i64, page: usize, cx: &mut Cx) {
        let b = &mut self.workspace.data.people;
        b.confirm = None;
        b.split = None;
        b.expanded = None;
        b.day = day;
        b.page = page;
        self.refresh_people(cx);
    }
    pub(super) fn remove_person_event(&mut self, id: i64, cx: &mut Cx) {
        let b = &mut self.workspace.data.people;
        if b.confirm != Some(id) {
            b.confirm = Some(id);
            cx.notify();
            return;
        }
        b.confirm = None;
        b.request += 1;
        let task = cx
            .background_executor()
            .spawn(async move { ai::delete_event(&host::path(), id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |p, cx| {
                let d = &mut p.workspace.data;
                match result {
                    Ok(()) => {
                        d.error.clear();
                        if d.people.events.len() == 1 {
                            if d.people.page > 0 {
                                d.people.page -= 1;
                            } else {
                                d.people.profile = None;
                            }
                        }
                    }
                    Err(e) => d.error = format!("删除失败 · {e:#}"),
                }
                p.refresh_people(cx);
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn people(&self, window: &Window, cx: &Cx) -> Div {
        let b = &self.workspace.data.people;
        if b.directory {
            return self.profile_directory(cx);
        }
        let state = host::state();
        let mode = host::mode();
        let status = if mode == 0 {
            "已关闭".to_owned()
        } else if !state.error.is_empty() {
            state.error.clone()
        } else if state.engine.is_empty() {
            "等待摄像头或模型启动…".into()
        } else {
            format!(
                "当前 {} 人   ·   {}   ·   {:.1} FPS   ·   {:.1} ms",
                state.people.len(),
                state.engine,
                state.fps,
                state.ms
            )
        };
        let status = if mode >= 3 && !state.reid.is_empty() {
            format!("{status}    ·    重识别 {}", state.reid)
        } else {
            status
        };
        let status = if mode == 4 && !state.face.is_empty() {
            format!("{status}   ·   人脸 {}", state.face)
        } else {
            status
        };
        let controls = row().flex_wrap().children(
            ["关闭", "仅检测", "检测并抓拍", "外观重识别", "外观＋人脸"]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    action(
                        cx,
                        format!("ai-mode-{i}"),
                        label,
                        mode == i as u8,
                        move |p, _, cx| {
                            p.workspace.data.error.clear();
                            if let Err(e) = host::configure(i as u8) {
                                p.workspace.data.error = e.to_string();
                            }
                            p.refresh_people(cx);
                        },
                    )
                }),
        );
        let title = row()
            .flex_wrap()
            .justify_between()
            .child(
                row()
                    .child(action(cx, "directory", "人物管理", true, |p, _, cx| {
                        p.open_directory(true, cx)
                    }))
                    .child(icon("scan-line", 20.).text_color(rgb(ACCENT)))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_lg()
                            .child("本机人物检测"),
                    ),
            )
            .child(controls);
        let day = b.day;
        let page = b.page;
        let filters = row()
            .flex_wrap()
            .flex_none()
            .when(day < 7, |v| {
                v.child(action(
                    cx,
                    "ai-older",
                    "前一天",
                    false,
                    move |p, _, cx| p.browse(day + 1, 0, cx),
                ))
            })
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ai::today(day)),
            )
            .when(day > 0, |v| {
                v.child(action(
                    cx,
                    "ai-newer",
                    "后一天",
                    false,
                    move |p, _, cx| p.browse(day - 1, 0, cx),
                ))
                .child(action(cx, "ai-today", "今天", false, |p, _, cx| {
                    p.browse(0, 0, cx)
                }))
            })
            .child(hint(format!("{} 组记录", b.total)))
            .child(div().flex_1())
            .when(page > 0, |v| {
                v.child(action(
                    cx,
                    "ai-prev",
                    "上一页",
                    false,
                    move |p, _, cx| p.browse(day, page - 1, cx),
                ))
            })
            .when((page + 1) * 12 < b.total, |v| {
                v.child(action(
                    cx,
                    "ai-next",
                    "下一页",
                    false,
                    move |p, _, cx| p.browse(day, page + 1, cx),
                ))
            });
        let filters = if let Some(id) = b.profile {
            row()
                .flex_wrap()
                .flex_none()
                .child(action(
                    cx,
                    "ai-all",
                    "返回日期",
                    false,
                    move |p, _, cx| {
                        p.workspace.data.people.profile = None;
                        p.browse(day, 0, cx)
                    },
                ))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("人物 P{id}   ·   {} 条记录", b.total)),
                )
                .child(div().flex_1())
                .when(page > 0, |v| {
                    v.child(action(
                        cx,
                        "ai-prev",
                        "上一页",
                        false,
                        move |p, _, cx| p.browse(day, page - 1, cx),
                    ))
                })
                .when((page + 1) * 12 < b.total, |v| {
                    v.child(action(
                        cx,
                        "ai-next",
                        "下一页",
                        false,
                        move |p, _, cx| p.browse(day, page + 1, cx),
                    ))
                })
        } else {
            filters
        };
        let mut events = column().w_full().gap_2();
        for (event, img, ready) in &b.events {
            let id = event.id;
            let offset = (event.offset - 2.).max(0.);
            let path = event.clip.clone();
            let profile = event.profile;
            let title = if event.manual {
                format!("P{profile}  ·  手动分组")
            } else if let Some(score) = event.face {
                if score > 0. {
                    format!("P{profile}  ·  人脸匹配  ·  相似度 {score:.2}")
                } else {
                    format!("P{profile}  ·  已学习人脸")
                }
            } else if profile == 0 {
                format!("事件 #{id}  ·  检测 {:.0}%", event.score * 100.)
            } else if event.similarity > 0. {
                format!("P{profile}  ·  疑似再现  ·  相似度 {:.2}", event.similarity)
            } else {
                format!("P{profile}  ·  首次记录")
            };
            let title = if event.name.is_empty() {
                title
            } else {
                format!("{}   ·   {title}", event.name)
            };
            let detail = format!(
                "{} – {}   ·   {:.1} 秒",
                ai::date(event.start, "%m-%d %H:%M:%S"),
                ai::date(event.end, "%H:%M:%S"),
                (event.end - event.start) as f64 / 1000.
            );
            let picture = || {
                div()
                    .w(px(56.))
                    .h(px(70.))
                    .flex_none()
                    .rounded_md()
                    .bg(rgb(BG))
                    .overflow_hidden()
                    .flex()
                    .justify_center()
                    .items_center()
                    .when_some(img.clone(), |v, pic| {
                        v.child(gpui::img(pic).size_full().object_fit(ObjectFit::Contain))
                    })
                    .when(img.is_none(), |v| v.child(icon("users", 20.)))
            };
            if let Some(group) = b.headers.get(&id) {
                let open = group.detail.is_some();
                let seconds = group.duration / 1000;
                let name = format!("{}  P{profile}", event.name).trim().to_string();
                let summary = format!(
                    "首次 {}   ·   最近 {}   ·   累计 {}分{:02}秒",
                    ai::date(group.first, "%H:%M:%S"),
                    ai::date(group.last, "%H:%M:%S"),
                    seconds / 60,
                    seconds % 60
                );
                let mut header = row()
                    .flex_none()
                    .flex_wrap()
                    .gap_3()
                    .p_2()
                    .rounded_lg()
                    .bg(rgb(BG))
                    .when(!open, |v| v.child(picture()))
                    .child(
                        column()
                            .flex_1()
                            .gap_1()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                            .child(hint(summary)),
                    )
                    .child(action(
                        cx,
                        format!("expand-{profile}"),
                        if open {
                            "收起".to_owned()
                        } else {
                            format!("展开 {} 条", group.count)
                        },
                        open,
                        move |p, _, cx| p.expand_events((!open).then_some((profile, 0)), cx),
                    ));
                if let Some(n) = group.detail.filter(|_| group.count > 12) {
                    header = header.child(
                        row()
                            .flex_wrap()
                            .child(hint(format!(
                                "第 {} / {} 页",
                                n + 1,
                                group.count.div_ceil(12)
                            )))
                            .when(n > 0, |v| {
                                v.child(action(
                                    cx,
                                    "ai-detail-prev",
                                    "较新记录",
                                    false,
                                    move |p, _, cx| p.expand_events(Some((profile, n - 1)), cx),
                                ))
                            })
                            .when((n + 1) * 12 < group.count, |v| {
                                v.child(action(
                                    cx,
                                    "ai-detail-next",
                                    "更早记录",
                                    false,
                                    move |p, _, cx| p.expand_events(Some((profile, n + 1)), cx),
                                ))
                            }),
                    );
                }
                events = events.child(header);
                if !open {
                    continue;
                }
            }
            let picture = picture();
            if b.split == Some(id) {
                events = events.child(
                    row()
                        .p_2()
                        .flex_none()
                        .flex_wrap()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(picture)
                        .child(
                            column()
                                .flex_1()
                                .gap_1()
                                .child(format!("将事件 #{id} 设为独立人物？"))
                                .child(hint("分配新编号，保留抓拍、特征和录像关联。")),
                        )
                        .child(action(
                            cx,
                            format!("cancel-split-{id}"),
                            "取消",
                            false,
                            |p, _, _| p.workspace.data.people.split = None,
                        ))
                        .child(action(
                            cx,
                            format!("confirm-split-{id}"),
                            "确认",
                            true,
                            move |p, _, cx| {
                                p.edit_profile(
                                    Change::Split {
                                        event: id,
                                        source: profile,
                                    },
                                    cx,
                                )
                            },
                        )),
                );
                continue;
            }
            if b.confirm == Some(id) {
                events = events.child(
                    row()
                        .flex_none()
                        .flex_wrap()
                        .p_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(0xf0cbd1))
                        .child(picture)
                        .child(
                            column()
                                .flex_1()
                                .gap_1()
                                .child(
                                    div()
                                        .text_color(rgb(RED))
                                        .child(format!("删除事件 #{id} 及其抓拍和特征？")),
                                )
                                .child(hint("保留原始录像和其他事件。此操作无法撤销。")),
                        )
                        .child(action(
                            cx,
                            format!("keep-{id}"),
                            "取消",
                            false,
                            |p, _, _| p.workspace.data.people.confirm = None,
                        ))
                        .child(
                            action(
                                cx,
                                format!("drop-{id}"),
                                "确认删除",
                                false,
                                move |p, _, cx| p.remove_person_event(id, cx),
                            )
                            .text_color(rgb(RED)),
                        ),
                );
                continue;
            }
            let entry=row().flex_none().p_2().gap_3().rounded_lg().border_1().border_color(rgb(LINE))
                .child(picture)
                .when(img.is_none(),|v|v.child(hint("暂无抓拍")))
                .child(column().flex_1().gap_1().child(div().font_weight(FontWeight::SEMIBOLD).child(title)).child(hint(detail)))
                .when(profile>0 && b.profile.is_none(),|v|v.child(action(cx,format!("person-{id}"),format!("跨日共 {} 条",event.visits),false,move|p,_,cx|{
                    p.workspace.data.people.profile=Some(profile);p.browse(day,0,cx);
                })))
                .when(!*ready,|v|v.child(hint(if event.clip.is_empty(){"未录像"}else{"未封存或已移除"})))
                .when(*ready,|v|v.child(action(cx,format!("event-{id}"),"回放",true,move|p,_,cx|{
                    let clip=json!({"relative_path":path,"device_id":"local","filename":path.rsplit('/').next(),"start_seconds":offset});
                    p.select(Page::Recordings,cx);
                    p.play_clip(clip,cx);
                })));
            let entry = entry.when(profile == 0 || event.visits > 1, |v| {
                v.child(action(
                    cx,
                    format!("split-{id}"),
                    if profile == 0 { "建档" } else { "拆分" },
                    false,
                    move |p, _, _| {
                        let b = &mut p.workspace.data.people;
                        b.confirm = None;
                        b.split = Some(id);
                    },
                ))
            });
            events = events.child(
                entry.flex_wrap().child(
                    action(
                        cx,
                        format!("remove-{id}"),
                        "删除",
                        false,
                        move |p, _, cx| p.remove_person_event(id, cx),
                    )
                    .text_color(rgb(RED)),
                ),
            );
        }
        if b.events.is_empty() {
            events = events.child(
                div()
                    .py_6()
                    .flex()
                    .justify_center()
                    .child(hint("当天暂无人物出现记录")),
            );
        }
        column().flex_1().child(card().flex_none().gap_2().child(title)
            .child(div().text_color(rgb(if state.error.is_empty(){ACCENT}else{RED})).child(status))
            .child(hint(if window.viewport_size().width<px(900.){"外观＋人脸会自动学习并抓拍 · 本机保存 7 天"}else{"“外观＋人脸”会抓拍并自动学习清晰人脸，可能误认。特征和事件仅存本机，保留 7 天或最近 10,000 条。"})))
            .child(card().flex_1().child(filters).child(div().id(SharedString::from(format!("ai-list-{day}-{page}-{}",b.profile.unwrap_or_default()))).flex_1().min_h_0().overflow_y_scroll().child(events)))
    }
}

impl Panel {
    pub(super) fn open_directory(&mut self, on: bool, cx: &mut Cx) {
        let d = &mut self.workspace.data;
        d.error.clear();
        d.notice.clear();
        let b = &mut d.people;
        b.directory = on;
        b.editing = None;
        b.merge = None;
        b.source = None;
        b.profile = None;
        let day = b.day;
        self.browse(day, 0, cx);
    }
    pub(super) fn edit_profile(&mut self, op: Change, cx: &mut Cx) {
        let d = &mut self.workspace.data;
        if d.people.saving {
            return;
        }
        d.people.saving = true;
        d.people.request += 1;
        d.error.clear();
        d.notice.clear();
        let split = matches!(&op, Change::Split { .. });
        let job = cx
            .background_executor()
            .spawn(async move { profiles::change(&host::path(), op) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |p, cx| {
                let d = &mut p.workspace.data;
                let b = &mut d.people;
                b.saving = false;
                match result {
                    Ok(id) => {
                        b.editing = None;
                        b.merge = None;
                        b.source = None;
                        b.split = None;
                        if split && b.profile.is_some() {
                            b.profile = Some(id);
                            b.page = 0;
                        }
                        if b.directory {
                            b.page = 0;
                        }
                        if p.workspace.page.get() == Page::People {
                            d.notice = if split {
                                format!("已分配新编号 P{id}，可在人物管理中备注姓名。")
                            } else {
                                format!("已更新人物 P{id}")
                            };
                        }
                    }
                    Err(e) => {
                        if p.workspace.page.get() == Page::People {
                            d.error = e.to_string();
                        }
                    }
                }
                p.refresh_people(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn profile_directory(&self, cx: &Cx) -> Div {
        let d = &self.workspace.data;
        let b = &d.people;
        let page = b.page;
        let header = row()
            .flex_none()
            .flex_wrap()
            .child(icon("users", 20.).text_color(rgb(ACCENT)))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_lg()
                    .child("人物管理"),
            )
            .child(hint(format!("{} 个人物分组", b.total)))
            .child(div().flex_1())
            .when(page > 0, |v| {
                v.child(action(
                    cx,
                    "people-prev",
                    "上一页",
                    false,
                    move |p, _, cx| p.browse(0, page - 1, cx),
                ))
            })
            .when((page + 1) * 12 < b.total, |v| {
                v.child(action(
                    cx,
                    "people-next",
                    "下一页",
                    false,
                    move |p, _, cx| p.browse(0, page + 1, cx),
                ))
            })
            .child(action(
                cx,
                "back-events",
                "返回事件",
                false,
                |p, _, cx| p.open_directory(false, cx),
            ));
        let mut top = card().flex_none().gap_2().child(header);
        if let Some(id) = b.editing {
            top = top.child(
                row()
                    .flex_wrap()
                    .child(format!("P{id} 姓名"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(140.))
                            .child(Input::new(&d.person_name)),
                    )
                    .child(action(
                        cx,
                        "save-person",
                        "保存",
                        true,
                        move |p, _, cx| {
                            let name = p.workspace.data.person_name.read(cx).value().to_string();
                            p.edit_profile(Change::Name(id, name), cx);
                        },
                    ))
                    .child(action(cx, "cancel-name", "取消", false, |p, _, _| {
                        p.workspace.data.people.editing = None
                    })),
            );
        } else if let Some(target) = b.merge {
            top = top.child(
                row()
                    .flex_wrap()
                    .child(
                        column()
                            .flex_1()
                            .gap_1()
                            .child(if let Some(source) = b.source {
                                format!("将 P{source} 的全部记录合入 P{target}？")
                            } else {
                                format!("保留 P{target}，请选择同一个人的另一个编号")
                            })
                            .child(hint(
                                "合并保留目标姓名。目标未命名时沿用来源姓名。抓拍与录像关联不变。",
                            )),
                    )
                    .when_some(b.source, |v, source| {
                        v.child(action(
                            cx,
                            "confirm-merge",
                            "确认合并",
                            true,
                            move |p, _, cx| p.edit_profile(Change::Merge { source, target }, cx),
                        ))
                    })
                    .child(action(cx, "cancel-merge", "取消", false, |p, _, _| {
                        let b = &mut p.workspace.data.people;
                        b.merge = None;
                        b.source = None;
                    })),
            );
        } else {
            top = top.child(hint(
                "点击“合并”选择要保留的编号。若同组混入其他人，打开“查看事件”对错误记录执行拆分。",
            ));
        }
        let mut list = column().w_full().gap_2();
        for (person, picture) in &b.cards {
            let id = person.id;
            let name = person.name.clone();
            let label = if name.is_empty() {
                format!("P{id}   ·   未命名")
            } else {
                format!("{name}   ·   P{id}")
            };
            let photo = div()
                .flex_none()
                .w(px(64.))
                .h(px(76.))
                .rounded_md()
                .bg(rgb(BG))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .when_some(picture.clone(), |v, pic| {
                    v.child(gpui::img(pic).size_full().object_fit(ObjectFit::Contain))
                })
                .when(picture.is_none(), |v| v.child(icon("users", 22.)));
            let entry = row()
                .flex_none()
                .flex_wrap()
                .p_2()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(rgb(if b.source == Some(id) || b.merge == Some(id) {
                    ACCENT
                } else {
                    LINE
                }))
                .child(photo)
                .child(
                    column()
                        .flex_1()
                        .gap_1()
                        .min_w(px(155.))
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                        .child(hint(format!(
                            "{} 条事件    ·    最近 {}",
                            person.events,
                            ai::date(person.last, "%m-%d %H:%M:%S")
                        ))),
                );
            let entry = if let Some(target) = b.merge {
                if target == id {
                    entry.child(hint("保留此编号"))
                } else {
                    entry.child(action(
                        cx,
                        format!("merge-source-{id}"),
                        if b.source == Some(id) {
                            "已选择"
                        } else {
                            "选择此人"
                        },
                        b.source == Some(id),
                        move |p, _, _| p.workspace.data.people.source = Some(id),
                    ))
                }
            } else {
                entry
                    .child(action(
                        cx,
                        format!("name-person-{id}"),
                        "备注姓名",
                        false,
                        move |p, w, cx| {
                            let d = &mut p.workspace.data;
                            d.people.editing = Some(id);
                            d.person_name
                                .update(cx, |v, cx| v.set_value(name.clone(), w, cx));
                        },
                    ))
                    .when(b.total > 1, |v| {
                        v.child(action(
                            cx,
                            format!("merge-target-{id}"),
                            "合并",
                            false,
                            move |p, _, _| {
                                let b = &mut p.workspace.data.people;
                                b.editing = None;
                                b.merge = Some(id);
                                b.source = None;
                            },
                        ))
                    })
                    .child(action(
                        cx,
                        format!("open-person-{id}"),
                        "查看事件",
                        true,
                        move |p, _, cx| {
                            let b = &mut p.workspace.data.people;
                            b.directory = false;
                            b.editing = None;
                            b.profile = Some(id);
                            p.browse(0, 0, cx);
                        },
                    ))
            };
            list = list.child(entry);
        }
        if b.cards.is_empty() {
            list = list.child(hint("暂无已分组的人物。可以在事件列表为未分组的记录建档。"));
        }
        column().flex_1().child(top).child(
            card().flex_1().child(
                div()
                    .id(SharedString::from(format!("people-list-{page}")))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            ),
        )
    }
}
#[derive(Default)]
pub(super) struct Timeline {
    groups: Vec<ai::DailyPerson>,
    day: i64,
    page: usize,
    expanded: Option<i64>,
    detail: usize,
    last: Option<Instant>,
    request: u64,
}
impl Timeline {
    pub(super) fn due(&self) -> bool {
        self.last
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
    }
    #[cfg(test)]
    pub(super) fn fixture_group(&self, detail: Option<usize>) -> bool {
        self.groups.len() == 4
            && self
                .groups
                .iter()
                .any(|g| g.profile == 36 && g.visits.len() == 14 && g.duration == 13000)
            && self.expanded.map(|_| self.detail) == detail
    }
    #[cfg(test)]
    pub(super) fn fixture_timeline(&self) -> bool {
        self.groups.len() == 1
            && self.groups[0]
                .visits
                .first()
                .is_some_and(|v| v.offset == 5. && v.end - v.start == 500)
    }
}
impl Panel {
    pub(super) fn refresh_timeline(&mut self, cx: &mut Cx) {
        let b = &mut self.workspace.data.timeline;
        b.last = Some(Instant::now());
        b.request += 1;
        let (req, day, page, expanded, detail) =
            (b.request, ai::today(b.day), b.page, b.expanded, b.detail);
        let settings = self.workspace.api.settings.read().unwrap().clone();
        let job = cx.background_executor().spawn(async move {
            let mut groups = ai::daily_people(&host::path(), &day)?;
            let page = page.min(groups.len().saturating_sub(1) / 12);
            let mut selected = None;
            for g in groups.iter_mut().skip(page * 12).take(12) {
                let open = expanded == Some(g.profile) && g.visits.len() > 1;
                if !open && g.visits.len() > 1 {
                    continue;
                }
                let index = if open {
                    detail.min((g.visits.len() - 1) / 12)
                } else {
                    0
                };
                if open {
                    selected = Some((g.profile, index));
                }
                for v in g.visits.iter_mut().skip(index * 12).take(12) {
                    v.ready = !v.clip.is_empty()
                        && monitor_storage::resolve_recording(&settings, &v.clip)
                            .is_ok_and(|p| p.is_file());
                }
            }
            Ok::<_, anyhow::Error>((groups, page, selected))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |p, cx| {
                let d = &mut p.workspace.data;
                let b = &mut d.timeline;
                if req != b.request {
                    return;
                }
                match result {
                    Ok((groups, page, selected)) => {
                        b.groups = groups;
                        b.page = page;
                        b.expanded = selected.map(|x| x.0);
                        b.detail = selected.map_or(0, |x| x.1);
                    }
                    Err(e) => {
                        if p.workspace.page.get() == Page::History {
                            d.error = e.to_string();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn log_detail(&mut self, id: Option<i64>, index: usize, cx: &mut Cx) {
        let b = &mut self.workspace.data.timeline;
        b.expanded = id;
        b.detail = index;
        self.refresh_timeline(cx)
    }
    fn log_page(&mut self, day: i64, page: usize, cx: &mut Cx) {
        let b = &mut self.workspace.data.timeline;
        b.day = day;
        b.page = page;
        b.groups.clear();
        self.log_detail(None, 0, cx)
    }
    pub(super) fn timeline(&self, cx: &Cx) -> Div {
        let b = &self.workspace.data.timeline;
        let (day, page) = (b.day, b.page);
        let live = host::state();
        let filters = row()
            .flex_none()
            .flex_wrap()
            .when(day < 7, |v| {
                v.child(action(
                    cx,
                    "log-before",
                    "前一天",
                    false,
                    move |p, _, cx| p.log_page(day + 1, 0, cx),
                ))
            })
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ai::today(day)),
            )
            .when(day > 0, |v| {
                v.child(action(
                    cx,
                    "log-after",
                    "后一天",
                    false,
                    move |p, _, cx| p.log_page(day - 1, 0, cx),
                ))
                .child(action(cx, "log-today", "今天", false, |p, _, cx| {
                    p.log_page(0, 0, cx)
                }))
            })
            .child(hint(format!("{} 组记录", b.groups.len())))
            .child(div().flex_1())
            .when(page > 0, |v| {
                v.child(action(
                    cx,
                    "log-prev",
                    "上一页",
                    false,
                    move |p, _, cx| p.log_page(day, page - 1, cx),
                ))
            })
            .when((page + 1) * 12 < b.groups.len(), |v| {
                v.child(action(
                    cx,
                    "log-next",
                    "下一页",
                    false,
                    move |p, _, cx| p.log_page(day, page + 1, cx),
                ))
            });
        let mut rows = column().w_full().gap_2();
        for g in b.groups.iter().skip(page * 12).take(12) {
            let id = g.profile;
            let title = if id > 0 {
                format!("{}  P{id}", g.name).trim().to_owned()
            } else {
                format!("未分组  #{}", g.visits[0].id)
            };
            let ongoing = day == 0
                && live
                    .people
                    .iter()
                    .any(|v| g.visits.iter().any(|e| v.id == e.id));
            let multiple = g.visits.len() > 1;
            let open = b.expanded == Some(id);
            let detail = b.detail;
            if multiple {
                let seconds = g.duration / 1000;
                let first = g.visits.last().unwrap().start;
                let end = g.visits.iter().map(|v| v.end).max().unwrap();
                let span = format!(
                    "首次 {}   ·   最近 {}   ·   累计 {}分{:02}秒",
                    ai::date(first, "%H:%M:%S"),
                    ai::date(end, "%H:%M:%S"),
                    seconds / 60,
                    seconds % 60
                );
                rows = rows.child(
                    row()
                        .flex_none()
                        .flex_wrap()
                        .p_3()
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .child(icon("users", 18.).text_color(rgb(ACCENT)))
                        .child(
                            column()
                                .gap_1()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                                .child(hint(span)),
                        )
                        .child(div().flex_1())
                        .when(ongoing, |v| {
                            v.child(div().text_color(rgb(ACCENT)).child("画面中"))
                        })
                        .child(action(
                            cx,
                            format!("details-{id}"),
                            if open {
                                "收起".to_string()
                            } else {
                                format!("展开 {} 条", g.visits.len())
                            },
                            open,
                            move |p, _, cx| p.log_detail((!open).then_some(id), 0, cx),
                        )),
                );
                if !open {
                    continue;
                }
                if g.visits.len() > 12 {
                    rows = rows.child(
                        row()
                            .flex_none()
                            .flex_wrap()
                            .child(hint(format!(
                                "共 {} 条   ·   第 {} / {} 页",
                                g.visits.len(),
                                detail + 1,
                                g.visits.len().div_ceil(12)
                            )))
                            .when(detail > 0, |v| {
                                v.child(action(
                                    cx,
                                    "detail-prev",
                                    "更新记录",
                                    false,
                                    move |p, _, cx| p.log_detail(Some(id), detail - 1, cx),
                                ))
                            })
                            .when((detail + 1) * 12 < g.visits.len(), |v| {
                                v.child(action(
                                    cx,
                                    "detail-next",
                                    "更早记录",
                                    false,
                                    move |p, _, cx| p.log_detail(Some(id), detail + 1, cx),
                                ))
                            }),
                    );
                }
            }
            for e in g
                .visits
                .iter()
                .skip(if multiple { detail * 12 } else { 0 })
                .take(12)
            {
                let ready = &e.ready;
                let ongoing = ongoing && live.people.iter().any(|v| v.id == e.id);
                let title = if multiple {
                    format!("记录 #{}", e.id)
                } else {
                    title.clone()
                };
                let seconds = (e.end - e.start).max(0) / 1000;
                let span = format!(
                    "{}  –  {}   ·   {}分{:02}秒",
                    ai::date(e.start, "%m-%d %H:%M:%S"),
                    ai::date(e.end, "%m-%d %H:%M:%S"),
                    seconds / 60,
                    seconds % 60
                );
                let path = e.clip.clone();
                let offset = (e.offset - 2.).max(0.);
                rows=rows.child(row().flex_none().flex_wrap().p_3().border_b_1().border_color(rgb(LINE))
                .child(icon("history",18.).text_color(rgb(ACCENT)))
                .child(column().gap_1().child(div().font_weight(FontWeight::SEMIBOLD).child(title)).child(hint(span)))
                .child(div().flex_1())
                .when(ongoing,|v|v.child(div().text_color(rgb(ACCENT)).child("画面中")))
                .when(!*ready,|v|v.child(hint(if e.clip.is_empty(){"未录像"}else{"未封存或已移除"})))
                .when(*ready,|v|v.child(action(cx,format!("log-play-{}",e.id),"回放",true,move|p,_,cx|{
                    let clip=json!({"relative_path":path,"device_id":"local","filename":path.rsplit('/').next(),"start_seconds":offset});
                    p.select(Page::Recordings,cx);p.play_clip(clip,cx);
                }))));
            }
        }
        if b.groups.is_empty() {
            rows = rows.child(div().py_6().child(hint("当天暂无人物出现记录")));
        }
        card().flex_1().min_h_0().child(filters).child(
            div()
                .id(SharedString::from(format!("log-{day}-{page}")))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(rows),
        )
    }
}
