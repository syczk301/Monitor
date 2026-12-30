use super::*;
impl Panel {
    pub(super) fn history(&self, window: &Window, cx: &Cx) -> Div {
        let legacy = self.workspace.data.legacy;
        column()
            .flex_1()
            .min_h_0()
            .child(
                row()
                    .flex_none()
                    .child(action(
                        cx,
                        "visit-log",
                        "人物出入",
                        !legacy,
                        |p, _, cx| {
                            p.workspace.data.legacy = false;
                            p.refresh_timeline(cx)
                        },
                    ))
                    .child(action(
                        cx,
                        "legacy-log",
                        "旧版访客记录",
                        legacy,
                        |p, _, _| p.workspace.data.legacy = true,
                    )),
            )
            .child(if legacy {
                self.legacy_history(window, cx)
            } else {
                self.timeline(cx)
            })
    }
    fn legacy_history(&self, window: &Window, cx: &Cx) -> Div {
        let d = &self.workspace.data;
        let visits = list(&d.visits);
        let all = !visits.is_empty() && visits.len() == d.selected.len();
        let short = window.viewport_size().height < px(600.);
        let unique = visits
            .iter()
            .filter_map(|v| v["person_id"].as_str())
            .filter(|p| !p.is_empty())
            .collect::<BTreeSet<_>>()
            .len();
        let summary = row().flex_none().gap_3().children(
            [
                ("history", "到访记录", visits.len()),
                ("users", "到访人数", unique),
                ("check", "已选记录", d.selected.len()),
            ]
            .into_iter()
            .map(|(symbol, label, value)| {
                row()
                    .flex_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(SURFACE))
                    .px_4()
                    .py(px(if short { 6. } else { 14. }))
                    .child(icon(symbol, 19.).text_color(rgb(ACCENT)))
                    .child(hint(label))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value.to_string()),
                    )
            }),
        );
        let mut page = column().flex_1().child(summary).child(
            row()
                .flex_wrap()
                .child(action(
                    cx,
                    "all",
                    if all { "取消全选" } else { "全选" },
                    all,
                    move |p, _, _| {
                        let d = &mut p.workspace.data;
                        d.selected = if all {
                            BTreeSet::new()
                        } else {
                            list(&d.visits)
                                .iter()
                                .filter_map(|v| v["id"].as_i64())
                                .collect()
                        };
                        d.confirm = false;
                    },
                ))
                .child(
                    action(
                        cx,
                        "delete",
                        format!("删除选中 ({})", d.selected.len()),
                        false,
                        |p, _, _| {
                            let d = &mut p.workspace.data;
                            d.confirm = !d.selected.is_empty();
                        },
                    )
                    .text_color(rgb(RED)),
                )
                .child(div().flex_1())
                .children([("daily", "日报"), ("weekly", "周报")].into_iter().map(
                    |(period, label)| {
                        action(cx, period, label, false, move |p, _, cx| {
                            p.fetch(&format!("/api/reports/{period}"), cx, |p, v, _| {
                                p.workspace.data.report = v
                            })
                        })
                    },
                )),
        );
        if d.confirm {
            page = page.child(
                row()
                    .child(format!("确定永久删除 {} 条记录？", d.selected.len()))
                    .child(
                        action(cx, "confirm", "确认删除", false, |p, _, cx| {
                            p.request(
                                "POST",
                                "/api/visits/bulk-delete",
                                json!({"visit_ids":p.workspace.data.selected}),
                                cx,
                                |p, _, cx| p.select(Page::History, cx),
                            );
                        })
                        .text_color(rgb(RED)),
                    )
                    .child(action(cx, "cancel-delete", "取消", false, |p, _, _| {
                        p.workspace.data.confirm = false
                    })),
            );
        }
        if !d.report.is_null() {
            page = page.child(
                row()
                    .child(format!(
                        "{} 天报告    到访人数 {}    平均停留 {:.1} 秒",
                        d.report["period_days"],
                        d.report["unique_persons"],
                        d.report["avg_dwell_seconds"].as_f64().unwrap_or_default()
                    ))
                    .child(action(cx, "close-report", "收起", false, |p, _, _| {
                        p.workspace.data.report = V::Null
                    })),
            );
        }
        if let Some((id, person)) = &d.editing {
            let path = if d.group {
                format!(
                    "/api/persons/{}/note",
                    monitor_web::percent_encode_query(person)
                )
            } else {
                format!("/api/visits/{id}/note")
            };
            page = page.child(
                row()
                    .child(format!("备注 · {person}"))
                    .child(div().flex_1().child(Input::new(&d.note)))
                    .child(action(
                        cx,
                        "group",
                        "该人员全部记录",
                        d.group,
                        |p, _, _| p.workspace.data.group = !p.workspace.data.group,
                    ))
                    .child(action(cx, "save", "保存", true, move |p, _, cx| {
                        let note = p.workspace.data.note.read(cx).value().to_string();
                        p.request("PATCH", &path, json!({"note":note}), cx, |p, _, cx| {
                            p.select(Page::History, cx)
                        });
                    }))
                    .child(action(cx, "cancel", "取消", false, |p, _, _| {
                        p.workspace.data.editing = None
                    })),
            );
        }
        let mut items = column().gap_0();
        let head = row()
            .px_3()
            .py_2()
            .flex_none()
            .bg(rgb(CONTROL))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(hint("选择").w(px(62.)))
            .child(hint("访客 / 停留").flex_1())
            .child(hint("到达 / 离开").w(px(174.)))
            .child(hint("备注").flex_1())
            .child(hint("操作").w(px(124.)));
        for v in visits {
            let Some(id) = v["id"].as_i64() else { continue };
            let selected = d.selected.contains(&id);
            let person = text(&v["person_id"]).to_owned();
            let note = text(&v["note"]).to_owned();
            items = items.child(
                row()
                    .p_3()
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(if selected { SELECTED } else { SURFACE }))
                    .child(
                        action(
                            cx,
                            format!("select-{id}"),
                            if selected { "已选" } else { "选择" },
                            selected,
                            move |p, _, _| {
                                let d = &mut p.workspace.data;
                                d.confirm = false;
                                if !d.selected.insert(id) {
                                    d.selected.remove(&id);
                                }
                            },
                        )
                        .w(px(62.)),
                    )
                    .child(
                        column()
                            .gap_1()
                            .flex_1()
                            .child(div().truncate().child(person.clone()))
                            .child(hint(format!(
                                "{} · {:.0} 秒",
                                text(&v["status"]),
                                v["stay_seconds"].as_f64().unwrap_or_default()
                            ))),
                    )
                    .child(
                        column()
                            .gap_1()
                            .w(px(174.))
                            .child(text(&v["appeared_at"]).to_owned())
                            .child(hint(text(&v["left_at"]).to_owned())),
                    )
                    .child(div().flex_1().truncate().child(note.clone()))
                    .child(action(
                        cx,
                        format!("edit-{id}"),
                        "备注",
                        false,
                        move |p, w, cx| {
                            let d = &mut p.workspace.data;
                            d.editing = Some((id, person.clone()));
                            d.group = false;
                            d.note
                                .update(cx, |input, cx| input.set_value(note.clone(), w, cx));
                        },
                    ))
                    .child(action(
                        cx,
                        format!("del-{id}"),
                        "删除",
                        false,
                        move |p, _, _| {
                            let d = &mut p.workspace.data;
                            d.selected = BTreeSet::from([id]);
                            d.confirm = true;
                        },
                    )),
            );
        }
        if visits.is_empty() && !d.busy {
            items = items.child(empty("history", "暂无到访记录").py_8());
        }
        page.child(
            card()
                .p_0()
                .gap_0()
                .flex_1()
                .overflow_hidden()
                .child(head)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .id("visits")
                        .overflow_y_scroll()
                        .child(items),
                ),
        )
    }
}
