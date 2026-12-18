use super::*;

impl Twc {
    /// The system disk as a ring: what could go, by kind, what else is used, what is free.
    pub(crate) fn disk_ring(&self, d: &Value, cx: &mut Context<Self>) -> Option<AnyElement> {
        let root = list(&d["filesystems"])
            .into_iter()
            .find(|f| f["mount"] == "/")?;
        let size = root["size"].as_u64()?;
        let used = root["used"].as_u64()?;
        let mut kinds: Vec<(String, u64)> = list(&d["cleanable"])
            .iter()
            .filter_map(|c| Some((self.tr(&format!("cl_{}", s(c, "id"))), c["bytes"].as_u64()?)))
            .collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        let rest: u64 = kinds.iter().skip(4).map(|k| k.1).sum();
        kinds.truncate(4);
        if rest > 0 {
            kinds.push((self.tr("ringMore"), rest));
        }
        let cleanable: u64 = kinds.iter().map(|k| k.1).sum();
        let colours: [u32; 5] = [0x2dd4bf, 0x60a5fa, 0xa78bfa, 0xf472b6, 0xfbbf24];
        let mut parts: Vec<(String, u64, gpui::Hsla)> = kinds
            .into_iter()
            .zip(colours)
            .map(|((name, bytes), c)| (name, bytes, gpui::rgb(c).into()))
            .collect();
        parts.push((
            self.tr("ringUsed"),
            used.saturating_sub(cleanable),
            gpui::rgb(0x64748b).into(),
        ));
        parts.push((
            self.tr("ringFree"),
            size.saturating_sub(used),
            cx.theme().border,
        ));
        let chart = gpui_component::chart::PieChart::new(parts.clone())
            .id("disk-ring")
            .value(|p| p.1 as f32)
            .color(|p| p.2)
            .inner_radius(52.)
            .outer_radius(80.);
        let legend = v_flex()
            .flex_1()
            .min_w(px(260.))
            .gap_1()
            .children(parts.into_iter().map(|(name, bytes, color)| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().size(px(10.)).rounded_sm().flex_none().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(name),
                    )
                    .child(ui::muted(cx, human(bytes)))
            }));
        let body = vec![
            h_flex()
                .w_full()
                .gap_6()
                .flex_wrap()
                .items_center()
                .child(div().size(px(180.)).flex_none().child(chart))
                .child(legend)
                .into_any_element(),
        ];
        Some(ui::card(cx, Some(self.tr("ringTitle")), body).into_any_element())
    }

    /// What can be removed, chosen by ticks; what takes something away is not ticked beforehand.
    pub(crate) fn cleanup_card(
        &mut self,
        id: u64,
        d: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let found = list(&d["cleanable"]);
        if found.is_empty() {
            let body =
                vec![ui::callout(cx, theme.success, self.tr("dkNothing")).into_any_element()];
            return ui::card(cx, Some(self.tr("dkClean")), body).into_any_element();
        }
        let bytes = |c: &Value| c["bytes"].as_u64().unwrap_or(0);
        // A tick that differs from the usual one is remembered in `open`.
        let ticked = |this: &Self, c: &Value| {
            let key = format!("clean-flip-{id}-{}", s(c, "id"));
            (c["careful"] != true) != this.open.contains(&key)
        };
        let chosen: Vec<Value> = found.iter().filter(|c| ticked(self, c)).cloned().collect();
        let total: u64 = found.iter().map(bytes).sum();
        let selected: u64 = chosen.iter().map(bytes).sum();
        let mut body = vec![
            ui::row()
                .child(ui::chip(
                    theme.primary,
                    self.trf("dkFree", &[("size", human(total))]),
                ))
                .child(ui::chip(
                    theme.success,
                    self.trf("dkChosen", &[("size", human(selected))]),
                ))
                .into_any_element(),
        ];
        for c in &found {
            let what = s(c, "id");
            let flip = format!("clean-flip-{id}-{what}");
            let shown = format!("clean-items-{id}-{what}");
            let open = self.open.contains(&shown);
            let items = strings(&c["items"]);
            let count = c["count"].as_u64().unwrap_or(0);
            let tick = self.checkbox(
                format!("clean-{id}-{what}"),
                ticked(self, c),
                cx,
                move |this, _| {
                    if !this.open.remove(&flip) {
                        this.open.insert(flip.clone());
                    }
                },
            );
            let mut row = v_flex().w_full().gap_1().py_1().child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(tick)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .child(self.tr(&format!("cl_{what}"))),
                            )
                            .child(ui::muted(cx, self.tr(&format!("cld_{what}")))),
                    )
                    // Every column has its own width, whether it is filled or not, so the
                    // rows line up.
                    .child(
                        h_flex()
                            .w(px(110.))
                            .flex_none()
                            .justify_end()
                            .items_center()
                            .children(
                                (c["careful"] == true)
                                    .then(|| ui::badge("warn", self.tr("dkCareful"))),
                            ),
                    )
                    .child(
                        h_flex()
                            .w(px(130.))
                            .flex_none()
                            .justify_end()
                            .items_center()
                            .children((!items.is_empty()).then(|| {
                                ui::button(SharedString::from(format!("clean-show-{id}-{what}")))
                                    .ghost()
                                    .label(if open {
                                        self.tr("dkHide")
                                    } else {
                                        self.trf("dkWhat", &[("n", count.to_string())])
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.open.remove(&shown) {
                                            this.open.insert(shown.clone());
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .child(ui::chip(theme.primary, human(bytes(c)))),
                    ),
            );
            if open {
                for item in items {
                    row = row.child(div().pl_8().child(ui::muted(cx, item)));
                }
            }
            body.push(row.into_any_element());
        }
        let ids: Vec<String> = chosen.iter().map(|c| s(c, "id")).collect();
        let mut summary = self.trf("dkCleanConfirm", &[("size", human(selected))]);
        for c in &chosen {
            summary.push_str(&format!(
                "\n- {} ({})",
                self.tr(&format!("cl_{}", s(c, "id"))),
                human(bytes(c))
            ));
        }
        let busy = self.m.is_busy(id, "clean");
        body.push(
            ui::row()
                .child(
                    ui::button(SharedString::from(format!("clean-run-{id}")))
                        .outline()
                        .loading(busy)
                        .disabled(busy || ids.is_empty())
                        .label(self.trf("dkCleanBtn", &[("size", human(selected))]))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirmed(
                                id,
                                "clean",
                                "CLEAN",
                                json!({"what": ids}),
                                summary.clone(),
                                "disk",
                                window,
                                cx,
                            )
                        })),
                )
                .into_any_element(),
        );
        ui::card(cx, Some(self.tr("dkClean")), body).into_any_element()
    }

    /// SMART of each physical disk: the verdict, heat, age, wear, and the counters before a failure.
    fn smart_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("smNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "smart", &self.tr("f2bLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["smart"]));
        if let Some(r) = self.m.result(id, "smart").cloned() {
            let disks = list(&r["disks"]);
            if r["installed"] != true {
                body.push(ui::callout(cx, theme.warning, self.tr("smMissing")).into_any_element());
            } else if disks.is_empty() {
                body.push(ui::muted(cx, self.tr("smNone")).into_any_element());
            }
            for d in disks {
                let color = match d["passed"].as_bool() {
                    Some(true) if list(&d["warnings"]).is_empty() => theme.success,
                    Some(true) => theme.warning,
                    Some(false) => theme.danger,
                    None => theme.muted_foreground,
                };
                let mut chips = ui::row().gap_1().flex_wrap();
                if let Some(t) = d["celsius"].as_f64() {
                    chips = chips.child(ui::chip(
                        if t >= 60.0 {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        },
                        format!("{t:.0} °C"),
                    ));
                }
                if let Some(h) = d["power_on_hours"].as_u64() {
                    chips = chips.child(ui::chip(
                        theme.muted_foreground,
                        self.trf("smAge", &[("d", (h / 24).to_string())]),
                    ));
                }
                if let Some(w) = d["wear_percent"].as_u64() {
                    chips = chips.child(ui::chip(
                        if w >= 80 {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        },
                        self.trf("smWear", &[("w", w.to_string())]),
                    ));
                }
                body.push(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(div().size(px(8.)).flex_none().rounded_full().bg(color))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .truncate()
                                        .text_color(theme.foreground)
                                        .child(s(&d, "model")),
                                )
                                .child(
                                    ui::muted(
                                        cx,
                                        format!(
                                            "{} · {}",
                                            s(&d, "device"),
                                            human(d["bytes"].as_u64().unwrap_or(0))
                                        ),
                                    )
                                    .text_xs(),
                                ),
                        )
                        .child(chips)
                        .into_any_element(),
                );
                for w in list(&d["warnings"]) {
                    body.push(
                        ui::callout(
                            cx,
                            if d["passed"] == false {
                                theme.danger
                            } else {
                                theme.warning
                            },
                            w.as_str().unwrap_or_default().to_owned(),
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        ui::card(cx, Some(self.tr("smTitle")), body).into_any_element()
    }

    pub(crate) fn disk_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            ui::row()
                .child(self.action_button(cx, id, "disk", &self.tr("load"), json!({}), true))
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &["disk", "clean", "swap", "swap-create", "swap-remove"],
        ));
        let Some(d) = self.m.result(id, "disk").cloned() else {
            return out;
        };
        out.push(self.swap_card(id, cx));
        out.push(self.smart_card(id, cx));
        let theme = cx.theme().clone();
        // File systems.
        let fs: Vec<AnyElement> = list(&d["filesystems"])
            .iter()
            .map(|f| {
                let pct = f["percent"].as_u64().unwrap_or(0);
                let color = if pct >= 90 {
                    theme.danger
                } else if pct >= 75 {
                    theme.warning
                } else {
                    theme.success
                };
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(s(f, "mount")),
                            )
                            .child(ui::muted(
                                cx,
                                format!(
                                    "{} / {} · {}",
                                    human(f["used"].as_u64().unwrap_or(0)),
                                    human(f["size"].as_u64().unwrap_or(0)),
                                    s(f, "kind")
                                ),
                            ))
                            .child(ui::chip(color, format!("{pct}%"))),
                    )
                    .child(ui::meter(cx, pct as f32 / 100.0, color))
                    .into_any_element()
            })
            .collect();
        out.push(ui::card(cx, Some(self.tr("dkFs")), fs).into_any_element());
        out.extend(self.disk_ring(&d, cx));
        out.push(self.cleanup_card(id, &d, cx));
        out.push(self.tree_card(id, cx));
        out.push(self.rotate_card(id, cx));
        // Big folders, on request.
        let dirs = list(&d["big_dirs"]);
        let mut body = vec![ui::muted(cx, self.tr("dkFoldersNote")).into_any_element()];
        let top = dirs
            .first()
            .and_then(|x| x["bytes"].as_u64())
            .unwrap_or(1)
            .max(1);
        for dir in &dirs {
            let bytes = dir["bytes"].as_u64().unwrap_or(0);
            body.push(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(s(dir, "path")),
                            )
                            .child(ui::muted(cx, human(bytes))),
                    )
                    .child(ui::meter(cx, bytes as f32 / top as f32, theme.primary))
                    .into_any_element(),
            );
        }
        body.push(
            self.action_button(
                cx,
                id,
                "disk",
                &self.tr("dkFoldersBtn"),
                json!({"folders": true}),
                false,
            )
            .into_any_element(),
        );
        let big = list(&d["big_files"]);
        if !big.is_empty() {
            body.push(ui::label(cx, self.tr("dkBigFiles")).into_any_element());
            for file in &big {
                body.push(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .child(s(file, "path")),
                        )
                        .child(ui::muted(cx, human(file["bytes"].as_u64().unwrap_or(0))))
                        .into_any_element(),
                );
            }
        }
        out.push(ui::card(cx, Some(self.tr("dkFolders")), body).into_any_element());
        // Disk health.
        let smart = list(&d["smart"]);
        let body: Vec<AnyElement> = if smart.is_empty() {
            vec![ui::muted(cx, self.tr("dkNoSmart")).into_any_element()]
        } else {
            smart
                .iter()
                .map(|p| {
                    let verdict = p[1].as_str().unwrap_or_default();
                    ui::row()
                        .child(
                            div()
                                .min_w(px(80.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(p[0].as_str().unwrap_or_default().to_owned()),
                        )
                        .child(ui::chip(
                            if verdict.eq_ignore_ascii_case("passed") || verdict == "OK" {
                                theme.success
                            } else {
                                theme.danger
                            },
                            verdict.to_owned(),
                        ))
                        .into_any_element()
                })
                .collect()
        };
        out.push(ui::card(cx, Some(self.tr("dkSmart")), body).into_any_element());
        // Schedules and backups.
        let tools = strings(&d["backup_tools"]);
        let schedules = strings(&d["schedules"]);
        let key = format!("sched-{id}");
        let open = self.open.contains(&key);
        let mut body = vec![if tools.is_empty() {
            ui::callout(cx, theme.warning, self.tr("dkNoBackup")).into_any_element()
        } else {
            ui::callout(
                cx,
                theme.success,
                self.trf("dkBackupTools", &[("list", tools.join(", "))]),
            )
            .into_any_element()
        }];
        body.push(
            ui::row()
                .child(ui::muted(
                    cx,
                    self.trf("dkSchedCount", &[("n", schedules.len().to_string())]),
                ))
                .child(
                    ui::button(SharedString::from(format!("sched-toggle-{id}")))
                        .ghost()
                        .label(self.tr(if open { "collapse" } else { "whatChanges" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open.remove(&key) {
                                this.open.insert(key.clone());
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
        if open {
            body.push(ui::pre(cx, schedules.join("\n")).into_any_element());
        }
        out.push(ui::card(cx, Some(self.tr("dkSched")), body).into_any_element());
        out
    }

    pub(crate) fn health_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("hlNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "health", &self.tr("hlRun"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["health", "docker-restart"]));
        if let Some(found) = self.m.result(id, "health").map(list) {
            if found.is_empty() {
                let good = cx.theme().success;
                body.push(ui::callout(cx, good, self.tr("hlNone")).into_any_element());
            }
            for b in found {
                let name = s(&b, "name");
                let container = b["kind"] == "container";
                let (action, params) = if container {
                    ("docker-restart", json!({"name": name}))
                } else {
                    ("restart", json!({"services": [name]}))
                };
                let button = self.ask_button(
                    format!("hl-{id}-{name}"),
                    self.tr("hlRestart"),
                    id,
                    action,
                    "RESTART",
                    params,
                    format!("{}: {name}", self.tr("hlRestart")),
                    "health",
                    cx,
                );
                body.push(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .py_1()
                        .child(
                            ui::row()
                                .child(ui::icon(
                                    if container { "container" } else { "server" },
                                    14.,
                                    cx.theme().danger,
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(name.clone()),
                                )
                                .child(ui::muted(cx, s(&b, "state")))
                                .child(div().flex_1())
                                .child(button),
                        )
                        .child(ui::log(cx, &strings(&b["log"]).join("\n")))
                        .into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("hlTitle")), body).into_any_element()
    }

    pub(crate) fn open_folder(
        &mut self,
        id: u64,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.act(id, "tree", json!({"path": path}), window, cx);
    }

    pub(crate) fn tree_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let go = |key: String, label: String, path: String, cx: &mut Context<Self>| {
            ui::button(SharedString::from(key)).label(label).on_click(
                cx.listener(move |this, _, window, cx| this.open_folder(id, &path, window, cx)),
            )
        };
        let mut roots = ui::row().gap_1();
        for root in ["/var", "/home", "/opt", "/srv", "/root", "/tmp"] {
            let button = go(
                format!("tree-{id}-{root}"),
                root.to_owned(),
                root.to_owned(),
                cx,
            );
            roots = roots.child(button);
        }
        let mut body = vec![
            ui::muted(cx, self.tr("trNote")).into_any_element(),
            roots.into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["tree", "delete"]));
        if let Some(tree) = self.m.result(id, "tree").cloned() {
            let here = s(&tree, "path");
            let up = std::path::Path::new(&here)
                .parent()
                .map(|p| p.display().to_string())
                .filter(|p| p != "/");
            let mut head = ui::row()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(here.clone()),
                )
                .child(ui::muted(cx, human(tree["bytes"].as_u64().unwrap_or(0))));
            if let Some(up) = up {
                head = head.child(go(format!("tree-up-{id}"), self.tr("trUp"), up, cx));
            }
            body.push(head.into_any_element());
            if tree["incomplete"] == true {
                body.push(ui::banner(cx, self.tr("trSlow"), false).into_any_element());
            }
            let entries = list(&tree["entries"]);
            let top = entries
                .first()
                .and_then(|e| e["bytes"].as_u64())
                .unwrap_or(1)
                .max(1);
            let mut rows: Vec<AnyElement> = Vec::new();
            for e in entries {
                let path = s(&e, "path");
                let dir = e["dir"] == true;
                let bytes = e["bytes"].as_u64().unwrap_or(0);
                let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                let (open, back) = (path.clone(), here.clone());
                let removable = e["removable"] == true;
                let question = self.trf("trAsk", &[("path", path.clone())]);
                let label = self.tr("trDelete");
                let delete = removable.then(|| {
                    let params = json!({"path": path});
                    ui::button(SharedString::from(format!("del-{id}-{path}")))
                        .ghost()
                        .danger()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let (params, back) = (params.clone(), back.clone());
                            let done: Done = Box::new(move |twc, words, window, cx| {
                                let then: Cont = Box::new(move |twc, _, window, cx| {
                                    twc.open_folder(id, &back, window, cx)
                                });
                                twc.run("delete", &[id], params, &words, window, cx, Some(then));
                            });
                            let blocks = vec![Block::Pre(question.clone())];
                            this.consent(&["DELETE"], blocks, &[id], true, done, window, cx);
                        }))
                });
                let line = h_flex()
                    .id(SharedString::from(format!("te-{id}-{path}")))
                    .w_full()
                    .gap_3()
                    .items_center()
                    .when(dir, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_folder(id, &open, window, cx)
                            }))
                    })
                    .child(ui::icon(
                        if dir { "folder" } else { "file" },
                        14.,
                        cx.theme().muted_foreground,
                    ))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                    .child(div().w(px(120.)).flex_none().child(ui::meter(
                        cx,
                        bytes as f32 / top as f32,
                        cx.theme().primary,
                    )))
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .child(ui::muted(cx, human(bytes))),
                    );
                // The button stands outside the clickable line, so deleting does not also open.
                rows.push(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(line))
                        .child(div().w(px(70.)).flex_none().children(delete))
                        .into_any_element(),
                );
            }
            body.push(
                div()
                    .id(SharedString::from(format!("tree-scroll-{id}")))
                    .w_full()
                    .max_h(px(420.))
                    .overflow_y_scrollbar()
                    .child(v_flex().w_full().gap_1().pr_4().children(rows))
                    .into_any_element(),
            );
        }
        ui::card(cx, Some(self.tr("trTitle")), body).into_any_element()
    }

    pub(crate) fn rotate_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("rtNote")).into_any_element(),
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "rotate-list",
                    &self.tr("rtRun"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["rotate-list", "rotate-add", "rotate-remove"]));
        if let Some(logs) = self.m.result(id, "rotate-list").map(list) {
            if logs.is_empty() {
                body.push(ui::muted(cx, self.tr("rtNone")).into_any_element());
            }
            for log in logs {
                let path = s(&log, "path");
                let by = log["covered_by"].as_str().map(str::to_owned);
                let button = if log["ours"] == true {
                    Some(("rotate-remove", "UNDO", "rtUndo", "rtAskUndo"))
                } else if by.is_none() {
                    Some(("rotate-add", "ROTATE", "rtAdd", "rtAsk"))
                } else {
                    None
                };
                let button = button.map(|(action, word, label, ask)| {
                    let question = self.trf(ask, &[("path", path.clone())]);
                    self.ask_button(
                        format!("rt-{id}-{path}"),
                        self.tr(label),
                        id,
                        action,
                        word,
                        json!({"path": path}),
                        question,
                        "rotate-list",
                        cx,
                    )
                });
                let note = match by {
                    Some(file) => self.trf("rtBy", &[("file", file)]),
                    None => self.tr("rtNobody"),
                };
                body.push(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_sm().truncate().child(path.clone()))
                                .child(ui::muted(cx, note).text_xs()),
                        )
                        .child(ui::muted(cx, human(log["bytes"].as_u64().unwrap_or(0))))
                        .children(button)
                        .into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("rtTitle")), body).into_any_element()
    }
}

impl Twc {
    /// Swap: what there is, and a way to make or remove a file of it.
    fn swap_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("swapNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "swap", &self.tr("swapLoad"), json!({}), false))
                .into_any_element(),
        ];
        if let Some(st) = self.m.result(id, "swap").cloned() {
            let areas = list(&st["areas"]);
            let memory = st["memory_mib"].as_u64().unwrap_or(0);
            let suggested = st["suggested_mib"].as_u64().unwrap_or(1024);
            let free = st["free_mib"].as_u64().unwrap_or(0);
            if areas.is_empty() {
                body.push(ui::callout(cx, theme.warning, self.tr("swapNone")).into_any_element());
            }
            for a in &areas {
                let size = a["size_mib"].as_u64().unwrap_or(0);
                let used = a["used_mib"].as_u64().unwrap_or(0);
                body.push(
                    ui::pairs(
                        cx,
                        vec![(
                            s(a, "name"),
                            format!("{} MiB, {} {} MiB", size, self.tr("swapUsed"), used),
                        )],
                    )
                    .into_any_element(),
                );
            }
            body.push(
                ui::pairs(
                    cx,
                    vec![
                        (self.tr("memory"), format!("{memory} MiB")),
                        (self.tr("swapFree"), format!("{free} MiB")),
                        (
                            "swappiness".to_owned(),
                            st["swappiness"]
                                .as_u64()
                                .map_or("—".into(), |n| n.to_string()),
                        ),
                    ],
                )
                .into_any_element(),
            );
            if areas.is_empty() {
                let mut row = ui::row().gap_2();
                let mut sizes = vec![suggested];
                for extra in [1024, 2048, 4096] {
                    if !sizes.contains(&extra) {
                        sizes.push(extra);
                    }
                }
                for mib in sizes {
                    row = row.child(self.ask_button(
                        format!("swap-make-{id}-{mib}"),
                        if mib == suggested {
                            format!("{} MiB ({})", mib, self.tr("swapSuggested"))
                        } else {
                            format!("{mib} MiB")
                        },
                        id,
                        "swap-create",
                        "SWAP",
                        json!({"mib": mib}),
                        self.trf("swapAskMake", &[("mib", mib.to_string())]),
                        "swap",
                        cx,
                    ));
                }
                body.push(row.into_any_element());
            } else if st["ours"] == true {
                body.push(
                    ui::row()
                        .child(self.ask_danger(
                            format!("swap-off-{id}"),
                            self.tr("swapRemove"),
                            id,
                            "swap-remove",
                            "SWAP",
                            json!({}),
                            self.tr("swapAskRemove"),
                            "swap",
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("swapTitle")), body).into_any_element()
    }
}
