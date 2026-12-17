use super::*;

impl Twc {
    pub(crate) fn bulk_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let command_card = self.exec_card(window, cx);
        let ids: Vec<u64> = self
            .m
            .servers()
            .iter()
            .filter_map(|s| s["id"].as_u64())
            .filter(|id| self.checked.contains(id))
            .collect();
        let working = |this: &Self, action: &str| ids.iter().any(|id| this.m.is_busy(*id, action));
        let run = |key: &'static str,
                   label: String,
                   action: &'static str,
                   params: Value,
                   primary: bool,
                   busy: bool,
                   ids: Vec<u64>,
                   cx: &mut Context<Self>| {
            ui::button(key)
                .label(label)
                .disabled(busy)
                .when(primary, |b| b.primary())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.catalogue = action == "programs";
                    this.bulk = Some((action.to_owned(), ids.clone()));
                    this.run(action, &ids, params.clone(), &[], window, cx, None);
                }))
        };
        let upgrade_btn = |key: &'static str,
                           label: String,
                           mode: &'static str,
                           busy: bool,
                           ids: Vec<u64>,
                           cx: &mut Context<Self>| {
            ui::button(key)
                .label(label)
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.bulk = Some(("upgrade".into(), ids.clone()));
                    this.rolling = false;
                    this.upgrade(
                        ids.iter().map(|id| (*id, json!({"mode": mode}))).collect(),
                        window,
                        cx,
                    );
                }))
        };
        let b_roll = {
            let ids = ids.clone();
            let busy = working(self, "preview-upgrade") || working(self, "upgrade");
            ui::button("b-roll")
                .label(self.tr("upgradeRolling"))
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.bulk = Some(("upgrade".into(), ids.clone()));
                    this.rolling = true;
                    this.upgrade(
                        ids.iter().map(|id| (*id, json!({"mode": "all"}))).collect(),
                        window,
                        cx,
                    );
                }))
        };
        let upgrading = working(self, "preview-upgrade") || working(self, "upgrade");
        let mut fix_buttons = v_flex().gap_2();
        for (fix, label) in [
            ("auto-updates-on", "fixAuto"),
            ("firewall-ufw", "fixFirewall"),
            ("ssh-password-off", "fixPassword"),
            ("ssh-root-login-off", "fixRoot"),
        ] {
            let targets = ids.clone();
            fix_buttons = fix_buttons.child(
                ui::button(SharedString::from(format!("bulk-fix-{fix}")))
                    .label(self.tr(label))
                    .w_full()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.bulk_fix(targets.clone(), fix.to_owned(), window, cx)
                    })),
            );
        }
        let b_check = run(
            "b-check",
            self.tr("checkAll"),
            "overview",
            json!({}),
            true,
            working(self, "overview"),
            ids.clone(),
            cx,
        );
        let b_diag = run(
            "b-diag",
            self.tr("diagnoseAll"),
            "diagnose",
            json!({"seconds": 5}),
            false,
            working(self, "diagnose"),
            ids.clone(),
            cx,
        );
        let b_updates = run(
            "b-updates",
            self.tr("listUpdates"),
            "updates",
            json!({}),
            false,
            working(self, "updates"),
            ids.clone(),
            cx,
        );
        let b_refresh = run(
            "b-refresh",
            self.tr("refreshIndexes"),
            "refresh",
            json!({}),
            false,
            working(self, "refresh"),
            ids.clone(),
            cx,
        );
        let b_sec = upgrade_btn(
            "b-sec",
            self.tr("securityAll"),
            "security",
            upgrading,
            ids.clone(),
            cx,
        );
        let b_all = upgrade_btn(
            "b-all",
            self.tr("upgradeAll"),
            "all",
            upgrading,
            ids.clone(),
            cx,
        );
        let b_programs = run(
            "b-programs",
            format!("{}…", self.tr("t_programs")),
            "programs",
            json!({}),
            false,
            working(self, "programs"),
            ids.clone(),
            cx,
        );
        // The actions in groups of a kind, each a column of buttons of the same width.
        let group =
            |cx: &mut Context<Self>, icon: &str, title: String, buttons: Vec<AnyElement>| {
                let theme = cx.theme().clone();
                v_flex()
                    .flex_1()
                    .min_w(px(210.))
                    .gap_2()
                    .p_4()
                    .rounded_xl()
                    .bg(theme.foreground.opacity(0.03))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .pb_1()
                            .child(ui::icon(icon, 15., theme.muted_foreground))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(title),
                            ),
                    )
                    .children(buttons)
            };
        let wide = |b: Button| b.w_full().into_any_element();
        let checks = group(
            cx,
            "search",
            self.tr("bulkCheck"),
            vec![wide(b_check), wide(b_diag)],
        );
        let updates = group(
            cx,
            "refresh-cw",
            self.tr("bulkUpdates"),
            vec![
                wide(b_updates),
                wide(b_refresh),
                wide(b_sec),
                wide(b_all),
                wide(b_roll),
            ],
        );
        let setup = group(cx, "settings", self.tr("bulkSetup"), vec![wide(b_programs)]);
        let fixes = group(
            cx,
            "shield-check",
            self.tr("fixAll"),
            vec![fix_buttons.into_any_element()],
        );
        let toolbar = h_flex()
            .w_full()
            .gap_3()
            .items_stretch()
            .flex_wrap()
            .child(checks)
            .child(updates)
            .child(fixes)
            .child(setup);
        let names = ui::row().gap_1().children(
            ids.iter()
                .filter_map(|id| self.m.server(*id))
                .map(|sv| ui::chip(cx.theme().muted_foreground, s(sv, "name"))),
        );
        let mut out = vec![
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(ui::icon_tile("layers", cx.theme().primary, 40.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(22.))
                                .font_weight(gpui::FontWeight::LIGHT)
                                .text_color(cx.theme().foreground)
                                .child(self.trf("selected", &[("n", ids.len().to_string())])),
                        )
                        .child(names),
                )
                .into_any_element(),
            toolbar.into_any_element(),
            command_card,
        ];
        let bulk = self.bulk.clone();
        let mut cards = Vec::new();
        for id in &ids {
            let Some(server) = self.m.server(*id).cloned() else {
                continue;
            };
            let job = bulk
                .as_ref()
                .filter(|b| b.1.contains(id))
                .and_then(|b| self.m.job(*id, &b.0))
                .cloned();
            let theme = cx.theme().clone();
            let sm = &server["summary"];
            let dot = match s(&server, "state").as_str() {
                "ok" => theme.success,
                "error" | "hostkey" => theme.danger,
                _ => theme.muted_foreground,
            };
            let tile = |cx: &mut Context<Self>, n: u64, label: String, color: gpui::Hsla| {
                let color = if n == 0 {
                    cx.theme().muted_foreground
                } else {
                    color
                };
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(cx.theme().foreground.opacity(0.04))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(color)
                            .child(n.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
            };
            let mut body = vec![
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().size(px(9.)).rounded_full().bg(dot).flex_none())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .truncate()
                                    .text_color(theme.foreground)
                                    .child(s(&server, "name")),
                            )
                            .child(
                                ui::muted(
                                    cx,
                                    format!("{}@{}", s(&server, "user"), s(&server, "host")),
                                )
                                .text_xs()
                                .truncate(),
                            ),
                    )
                    .child({
                        let id = *id;
                        ui::button(SharedString::from(format!("open-{id}")))
                            .label(self.tr("open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(id);
                                this.checked.clear();
                                this.select_mode = false;
                                cx.notify();
                            }))
                    })
                    .into_any_element(),
            ];
            if !sm.is_null() {
                body.push(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(tile(
                            cx,
                            sm["problems"].as_u64().unwrap_or(0),
                            self.tr("problems"),
                            theme.danger,
                        ))
                        .child(tile(
                            cx,
                            sm["warnings"].as_u64().unwrap_or(0),
                            self.tr("warnings"),
                            theme.warning,
                        ))
                        .child(tile(
                            cx,
                            sm["security"].as_u64().unwrap_or(0),
                            self.tr("security"),
                            theme.danger,
                        ))
                        .when(sm["reboot"] == true, |r| {
                            r.child(tile(cx, 1, self.tr("reboot"), theme.warning))
                        })
                        .into_any_element(),
                );
            }
            body.extend(self.bulk_job(cx, &server, job.as_ref()));
            cards.push(
                div()
                    .flex_1()
                    .min_w(px(360.))
                    .max_w(px(640.))
                    .child(ui::card(cx, None, body))
                    .into_any_element(),
            );
        }
        out.push(
            h_flex()
                .w_full()
                .gap_3()
                .items_start()
                .flex_wrap()
                .children(cards)
                .into_any_element(),
        );
        if self.catalogue {
            out.extend(self.bulk_catalogue(cx, &ids));
        }
        out
    }

    /// A command of your own for every ticked server: typed here or taken from the kept ones
    /// of the terminal, shown to the person with the servers before it runs.
    fn exec_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let input = match &self.exec_input {
            Some(input) => input.clone(),
            None => {
                let hint = self.tr("execHint");
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
                self.exec_input = Some(input.clone());
                input
            }
        };
        let mut kept = ui::row().gap_1().flex_wrap();
        for (at, command) in self.prefs.snippets.clone().into_iter().enumerate() {
            let typed = command.clone();
            let field = input.clone();
            kept = kept.child(
                ui::button(SharedString::from(format!("exec-kept-{at}")))
                    .small()
                    .label(command)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        field.update(cx, |f, cx| f.set_value(typed.clone(), window, cx));
                    })),
            );
        }
        let field = input.clone();
        let run = ui::button("exec-run")
            .primary()
            .label(self.tr("execRun"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let command = field.read(cx).value().trim().to_owned();
                let ids: Vec<u64> = this
                    .m
                    .servers()
                    .iter()
                    .filter_map(|s| s["id"].as_u64())
                    .filter(|id| this.checked.contains(id))
                    .collect();
                if command.is_empty() || ids.is_empty() {
                    return;
                }
                let blocks = vec![Block::Pre(command.clone())];
                let shown = ids.clone();
                let done: Done = Box::new(move |twc, words, window, cx| {
                    twc.bulk = Some(("exec".into(), ids.clone()));
                    twc.run(
                        "exec",
                        &ids,
                        json!({"command": command}),
                        &words,
                        window,
                        cx,
                        None,
                    );
                });
                this.consent(&["RUN"], blocks, &shown, true, done, window, cx);
            }));
        let field = input.clone();
        let keep = ui::button("exec-keep")
            .label(self.tr("execKeep"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let command = field.read(cx).value().trim().to_owned();
                if !command.is_empty() && !this.prefs.snippets.contains(&command) {
                    this.prefs.snippets.push(command);
                    this.prefs.save(&tw_client::state::config_dir());
                    cx.notify();
                }
            }));
        ui::card(
            cx,
            Some(self.tr("execTitle")),
            vec![
                ui::muted(cx, self.tr("execNote")).into_any_element(),
                div()
                    .w_full()
                    .child(Input::new(&input).small())
                    .into_any_element(),
                ui::row().child(run).child(keep).into_any_element(),
                kept.into_any_element(),
            ],
        )
        .into_any_element()
    }

    pub(crate) fn bulk_fix(
        &mut self,
        ids: Vec<u64>,
        fix: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bulk = Some(("fix-apply".into(), ids.clone()));
        let then: Cont = {
            let fix = fix.clone();
            Box::new(move |twc, _, window, cx| {
                let ready: Vec<u64> = ids
                    .iter()
                    .copied()
                    .filter(|id| {
                        twc.m
                            .result(*id, "fixes")
                            .map(list)
                            .unwrap_or_default()
                            .iter()
                            .any(|f| s(f, "id") == fix && f["met"] == true)
                    })
                    .collect();
                for id in ids.iter().filter(|id| !ready.contains(id)) {
                    let reason = twc
                        .m
                        .result(*id, "fixes")
                        .map(list)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|f| s(f, "id") == fix)
                        .map(|f| s(&f, "reason"))
                        .filter(|r| !r.is_empty())
                        .unwrap_or_else(|| twc.tr("condNot"));
                    let text = format!("{}: {reason}", twc.m.name(*id));
                    twc.toast(NotificationType::Warning, text, window, cx);
                }
                if !ready.is_empty() {
                    twc.apply_fix(ready, fix.clone(), window, cx);
                }
            })
        };
        let targets: Vec<u64> = match &self.bulk {
            Some((_, ids)) => ids.clone(),
            None => Vec::new(),
        };
        self.run("fixes", &targets, json!({}), &[], window, cx, Some(then));
    }

    pub(crate) fn bulk_job(
        &self,
        cx: &mut Context<Self>,
        server: &Value,
        job: Option<&Value>,
    ) -> Vec<AnyElement> {
        let id = server["id"].as_u64().unwrap_or_default();
        let mut out = Vec::new();
        let Some(job) = job else {
            if let Some(message) = server["message"].as_str().filter(|m| !m.is_empty()) {
                out.push(ui::muted(cx, error_text(self.lang(), message)).into_any_element());
            }
            return out;
        };
        let state = s(job, "state");
        if matches!(state.as_str(), "queued" | "running") {
            out.extend(self.progress(cx, id, &s(job, "action")));
            return out;
        }
        out.push(
            ui::badge(
                match state.as_str() {
                    "done" => "good",
                    "failed" => "critical",
                    _ => "",
                },
                self.tr(&state),
            )
            .into_any_element(),
        );
        if state == "failed" {
            out.push(ui::text(cx, s(job, "error")).text_sm().into_any_element());
            return out;
        }
        let r = &job["result"];
        match s(job, "action").as_str() {
            "programs" => {
                let all = list(r);
                let have = all.iter().filter(|e| e["installed"] == true).count();
                out.push(
                    ui::muted(
                        cx,
                        self.trf(
                            "installedOf",
                            &[("n", have.to_string()), ("m", all.len().to_string())],
                        ),
                    )
                    .into_any_element(),
                );
            }
            "overview" => {
                for a in list(&r["audit"])
                    .iter()
                    .filter(|a| a["severity"] == "problem" || a["severity"] == "warn")
                {
                    let text = tw_client::i18n::audit_text(self.lang(), a)
                        .map_or_else(|| s(a, "text"), |t| t.0);
                    out.push(compact_row(cx, &s(a, "severity"), text));
                }
            }
            "diagnose" => {
                let findings = list(&r["findings"]);
                if findings.is_empty() {
                    out.push(ui::muted(cx, self.tr("nothing")).into_any_element());
                }
                for x in &findings {
                    out.push(compact_row(cx, &s(x, "level").to_lowercase(), s(x, "text")));
                }
            }
            "updates" => {
                let packages = list(&r["packages"]);
                let text = if packages.is_empty() {
                    self.tr("upToDate")
                } else {
                    packages
                        .iter()
                        .map(|p| {
                            format!(
                                "{} {} {}",
                                if p["security"] == true { "!" } else { " " },
                                s(p, "name"),
                                s(p, "new")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                out.push(ui::pre(cx, text).into_any_element());
            }
            _ => {
                if let Some(text) = r["text"].as_str() {
                    // A long log shows its last lines; the whole of it is kept on the server.
                    let lines: Vec<&str> = text.lines().collect();
                    let shown = 12;
                    if lines.len() > shown {
                        out.push(
                            ui::muted(
                                cx,
                                self.trf(
                                    "logCut",
                                    &[("n", (lines.len() - shown).to_string())],
                                ),
                            )
                            .text_xs()
                            .into_any_element(),
                        );
                    }
                    let tail = lines[lines.len().saturating_sub(shown)..].join("\n");
                    out.push(ui::pre(cx, tail).into_any_element());
                }
            }
        }
        out
    }

    pub(crate) fn batches_push(&mut self, ids: Vec<u64>, then: Cont) {
        self.push_batch(ids, then);
    }

    /// `apt update` first, then `then`.
    pub(crate) fn run_refresh(
        &mut self,
        id: u64,
        then: Cont,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run("refresh", &[id], json!({}), &[], window, cx, Some(then));
    }

    /// Every server in one table: what its last check found.
    pub(crate) fn fleet_view(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let servers: Vec<Value> = self.m.servers().to_vec();
        let (bad, warn, good) = (cx.theme().danger, cx.theme().warning, cx.theme().success);
        let mut out = vec![
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(ui::icon_tile(
                    "layout-dashboard",
                    cx.theme().primary,
                    40.,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .child(self.tr("fleetTitle")),
                        )
                        .child(ui::muted(cx, self.tr("fleetNote"))),
                )
                .child(
                    ui::button("fleet-check-all")
                        .primary()
                        .label(self.tr("checkAllBtn"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command(Command::CheckAll, window, cx)
                        })),
                )
                .into_any_element(),
        ];
        for server in servers {
            let id = server["id"].as_u64().unwrap_or_default();
            let o = self.m.overview.get(&id).map(|o| o.1.clone());
            let busy = self.m.is_busy(id, "overview");
            let (score, problems, warnings, updates, security, reboot, services) = match &o {
                Some(o) => {
                    let audit = list(&o["audit"]);
                    let n = |level: &str| audit.iter().filter(|a| a["severity"] == level).count();
                    (
                        o["score"].as_i64(),
                        Some(n("problem")),
                        Some(n("warn")),
                        o["updates"].as_array().map(Vec::len),
                        o["security_count"].as_u64(),
                        o["reboot_required"].as_bool(),
                        o["services"].as_array().map(Vec::len),
                    )
                }
                None => (None, None, None, None, None, None, None),
            };
            let score_color = score.map_or(cx.theme().muted_foreground, |n| {
                if n >= 85 {
                    good
                } else if n >= 60 {
                    warn
                } else {
                    bad
                }
            });
            let state = s(&server, "state");
            let dot = match state.as_str() {
                "ok" | "ready" | "connected" => good,
                "error" | "hostkey" => bad,
                _ => cx.theme().muted_foreground,
            };
            let chip = |color: gpui::Hsla, text: String| ui::chip(color, text).into_any_element();
            let mut chips: Vec<AnyElement> = Vec::new();
            if let Some(p) = problems.filter(|p| *p > 0) {
                chips.push(chip(
                    bad,
                    format!("{p} {}", self.tr("problems").to_lowercase()),
                ));
            }
            if let Some(w) = warnings.filter(|w| *w > 0) {
                chips.push(chip(
                    warn,
                    format!("{w} {}", self.tr("warnings").to_lowercase()),
                ));
            }
            if let Some(u) = updates.filter(|u| *u > 0) {
                chips.push(chip(
                    warn,
                    format!(
                        "{} {u} · {}",
                        self.tr("waitingUpdates"),
                        security.unwrap_or(0)
                    ),
                ));
            }
            if reboot == Some(true) {
                chips.push(chip(warn, self.tr("rebootNeeded")));
            }
            if let Some(n) = services.filter(|n| *n > 0) {
                chips.push(chip(warn, format!("{} {n}", self.tr("restartSvc"))));
            }
            if o.is_some() && chips.is_empty() {
                chips.push(chip(good, self.tr("allGood")));
            }
            let checked = server["checked"].as_u64().unwrap_or(0);
            let row = h_flex()
                .id(SharedString::from(format!("fleet-{id}")))
                .w_full()
                .gap_4()
                .p_4()
                .items_center()
                .rounded_lg()
                .border_1()
                .border_color(gpui::transparent_black())
                .bg(cx.theme().foreground.opacity(0.03))
                .cursor_pointer()
                .hover(|d| d.border_color(cx.theme().primary))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = Some(id);
                    this.checked.clear();
                    this.fleet = None;
                    this.tab = 0;
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(64.))
                        .flex_none()
                        .text_size(px(30.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(score_color)
                        .child(score.map_or("—".to_owned(), |n| n.to_string())),
                )
                .child(
                    v_flex()
                        .w(px(230.))
                        .flex_none()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().size(px(8.)).rounded_full().bg(dot))
                                .child(
                                    div()
                                        .min_w_0()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .child(s(&server, "name")),
                                ),
                        )
                        .child(ui::muted(
                            cx,
                            format!("{}@{}", s(&server, "user"), s(&server, "host")),
                        )),
                )
                .child(ui::row().gap_1().flex_1().children(chips))
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if busy {
                            self.tr("checking")
                        } else if checked == 0 {
                            self.tr("neverChecked")
                        } else {
                            stamp(checked)
                        }),
                );
            out.push(row.into_any_element());
        }
        if let Some(card) = self.compare_card(cx) {
            out.push(card);
        }
        out.push(self.sites_card(cx));
        out
    }

    /// The same facts of every checked server in one table; a row where they differ is marked.
    pub(crate) fn compare_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let checked: Vec<(String, Value)> = self
            .m
            .servers()
            .iter()
            .filter_map(|s| {
                let id = s["id"].as_u64()?;
                Some((
                    s["name"].as_str()?.to_owned(),
                    self.m.overview.get(&id)?.1.clone(),
                ))
            })
            .collect();
        if checked.len() < 2 {
            return None;
        }
        let fact = |o: &Value| -> Vec<String> {
            let scan = &o["scan"];
            let open = list(&scan["listener_queues"])
                .iter()
                .filter(|l| {
                    let a = l["address"].as_str().unwrap_or_default();
                    !(a.starts_with("127.") || a == "::1")
                })
                .filter_map(|l| l["port"].as_u64())
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            vec![
                s(scan, "os"),
                s(scan, "kernel"),
                format!(
                    "{} × {}",
                    scan["cpu_count"].as_u64().unwrap_or(0),
                    gib(scan["memory_total_kib"].as_u64().unwrap_or(0))
                ),
                s(scan, "virtualization"),
                o["score"].as_i64().map_or("—".into(), |n| n.to_string()),
                o["update_count"]
                    .as_u64()
                    .or_else(|| o["updates"].as_array().map(|a| a.len() as u64))
                    .map_or("—".into(), |n| n.to_string()),
                open.to_string(),
            ]
        };
        let facts: Vec<Vec<String>> = checked.iter().map(|c| fact(&c.1)).collect();
        let labels = [
            self.tr("system"),
            self.tr("kernel"),
            format!("{} / {}", self.tr("cpu"), self.tr("memory")),
            self.tr("virt"),
            self.tr("score"),
            self.tr("updates"),
            self.tr("cmpOpen"),
        ];
        let mut header = vec![self.tr("cmpName")];
        header.extend(checked.iter().map(|c| c.0.clone()));
        let rows: Vec<Vec<String>> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let same = facts.iter().all(|f| f[i] == facts[0][i]);
                let mut row = vec![format!("{}{label}", if same { "" } else { "≠ " })];
                row.extend(facts.iter().map(|f| f[i].clone()));
                row
            })
            .collect();
        let mut body = vec![
            ui::muted(cx, self.tr("cmpNote")).into_any_element(),
            ui::table(cx, header, rows).into_any_element(),
        ];
        // Two servers: also what runs, listens or is tuned on one and not on the other.
        if checked.len() == 2 {
            let deep: Vec<Vec<String>> = tw_client::compare::compare(&checked[0].1, &checked[1].1)
                .into_iter()
                .filter(|r| {
                    !r.same()
                        && ["services", "ports", "failed", "firewall", "sysctl"].contains(&r.label)
                })
                .map(|r| vec![self.tr(&format!("cmp_{}", r.label)), r.left, r.right])
                .collect();
            if !deep.is_empty() {
                body.push(ui::divider(cx).into_any_element());
                body.push(
                    ui::table(
                        cx,
                        vec![
                            self.tr("cmpName"),
                            checked[0].0.clone(),
                            checked[1].0.clone(),
                        ],
                        deep,
                    )
                    .into_any_element(),
                );
            }
        }
        Some(ui::card(cx, Some(self.tr("cmpTitle")), body).into_any_element())
    }

    /// Websites watched from this computer.
    pub(crate) fn sites_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let results = self
            .site_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let busy = self.site_busy.load(std::sync::atomic::Ordering::SeqCst);
        let mut body = vec![ui::muted(cx, self.tr("sitesNote")).into_any_element()];
        for url in self.sites.clone() {
            let (color, text) = match results.get(&url) {
                None => (theme.muted_foreground, self.tr("siteWait")),
                Some(o) if o.up() => {
                    let mut t = format!("{} · {} ms", o.status.unwrap_or(0), o.ms.unwrap_or(0));
                    if let Some(d) = o.cert_days {
                        t.push_str(&format!(
                            " · {}",
                            self.trf("siteCert", &[("n", d.to_string())])
                        ));
                    }
                    let soon = o.cert_days.is_some_and(|d| d <= 14);
                    (if soon { theme.warning } else { theme.success }, t)
                }
                Some(o) => (
                    theme.danger,
                    o.status.map_or_else(
                        || self.tr("siteDown"),
                        |c| self.trf("siteCode", &[("code", c.to_string())]),
                    ),
                ),
            };
            let gone = url.clone();
            body.push(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(url.clone()),
                    )
                    .child(ui::chip(color, text))
                    .child(
                        ui::button(SharedString::from(format!("site-del-{url}")))
                            .ghost()
                            .label(self.tr("siteRemove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sites.retain(|s| *s != gone);
                                tw_client::sites::save(
                                    &tw_client::state::config_dir(),
                                    &this.sites,
                                );
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        let input = self.site_input.clone();
        body.push(
            ui::row()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.))
                        .child(Input::new(&self.site_input).small()),
                )
                .child(
                    ui::button("site-add")
                        .label(self.tr("siteAdd"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let url = input.read(cx).value().trim().to_owned();
                            if !tw_client::sites::valid(&url) {
                                let text = this.tr("siteInvalid");
                                this.toast(NotificationType::Error, text, window, cx);
                                return;
                            }
                            if !this.sites.contains(&url) {
                                this.sites.push(url);
                                tw_client::sites::save(
                                    &tw_client::state::config_dir(),
                                    &this.sites,
                                );
                            }
                            input.update(cx, |i, cx| i.set_value("", window, cx));
                            this.check_sites();
                            cx.notify();
                        })),
                )
                .child(
                    ui::button("site-check")
                        .primary()
                        .loading(busy)
                        .disabled(busy || self.sites.is_empty())
                        .label(self.tr("siteCheck"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_sites();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
        ui::card(cx, Some(self.tr("sitesTitle")), body).into_any_element()
    }
}

/// One finding on one line: a small icon of its weight and the words.
fn compact_row(cx: &App, severity: &str, text: String) -> AnyElement {
    let theme = cx.theme();
    let (icon, color) = match severity {
        "problem" | "critical" | "serious" => ("circle-alert", theme.danger),
        "warn" | "warning" => ("triangle-alert", theme.warning),
        _ => ("info", theme.muted_foreground),
    };
    h_flex()
        .w_full()
        .gap_2()
        .items_start()
        .child(div().pt_0p5().flex_none().child(ui::icon(icon, 14., color)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(theme.foreground)
                .child(text),
        )
        .into_any_element()
}
