use super::*;

impl Twc {
    /// Preview first, then ask for the word, then upgrade.
    pub(crate) fn upgrade(
        &mut self,
        plans: Vec<(u64, Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if plans.is_empty() {
            return;
        }
        let text = self.tr("preparing");
        self.toast(NotificationType::Info, text, window, cx);
        let then: Cont = {
            let plans = plans.clone();
            Box::new(move |twc, jobs, window, cx| {
                let ready: Vec<(u64, Value, Vec<Value>)> = jobs
                    .iter()
                    .filter(|j| j["state"] == "done" && !list(&j["result"]).is_empty())
                    .filter_map(|j| {
                        let server = j["server"].as_u64()?;
                        let params = plans.iter().find(|p| p.0 == server)?.1.clone();
                        Some((server, params, list(&j["result"])))
                    })
                    .collect();
                if ready.is_empty() {
                    // A failed preview has already said why.
                    if jobs.iter().all(|j| j["state"] == "done") {
                        let text = twc.tr("noChange");
                        twc.toast(NotificationType::Info, text, window, cx);
                    }
                    return;
                }
                let mut blocks = Vec::new();
                for (server, params, packages) in &ready {
                    blocks.push(Block::Heading(format!(
                        "{} — {}",
                        twc.m.name(*server),
                        twc.trf("upgradePlan", &[("n", packages.len().to_string())])
                    )));
                    let skip = strings(&params["skip"]);
                    let skipped: Vec<String> = packages
                        .iter()
                        .map(|p| s(p, "name"))
                        .filter(|n| skip.contains(n))
                        .collect();
                    if !skipped.is_empty() {
                        blocks.push(Block::Banner(
                            twc.trf("skippedWanted", &[("list", skipped.join(", "))]),
                        ));
                    }
                    let lines: Vec<String> = packages
                        .iter()
                        .map(|p| {
                            let old = if s(p, "old").is_empty() {
                                format!("({})", twc.tr("newDep"))
                            } else {
                                s(p, "old")
                            };
                            format!("{}  {old} → {}", s(p, "name"), s(p, "new"))
                        })
                        .collect();
                    blocks.push(Block::Pre(lines.join("\n")));
                }
                blocks.push(Block::Banner(twc.tr("upgradeWarn")));
                let ids: Vec<u64> = ready.iter().map(|r| r.0).collect();
                let done: Done = Box::new(move |twc, words, window, cx| {
                    if std::mem::take(&mut twc.rolling) {
                        twc.roll_upgrade(ready.clone(), words, window, cx);
                        return;
                    }
                    // The server installs only if apt still proposes exactly the list shown.
                    let mut jobs = Vec::new();
                    for (server, params, packages) in &ready {
                        let mut p = params.clone();
                        p["plan"] = json!(packages);
                        if let Ok(j) = twc.m.start("upgrade", &[*server], p, &words) {
                            jobs.extend(j);
                        }
                    }
                    let again: Vec<(u64, Value)> =
                        ready.iter().map(|r| (r.0, r.1.clone())).collect();
                    twc.batches_push(
                        jobs,
                        Box::new(move |twc, done, window, cx| {
                            let stale: Vec<u64> = done
                                .iter()
                                .filter(|j| j["kind"] == "stale-plan")
                                .filter_map(|j| j["server"].as_u64())
                                .collect();
                            for (server, _) in &again {
                                if !stale.contains(server) {
                                    twc.m.form(*server).chosen.clear();
                                }
                                twc.act(*server, "updates", json!({}), window, cx);
                                twc.act(*server, "overview", json!({}), window, cx);
                            }
                            if !stale.is_empty() {
                                let text = twc.tr("stale");
                                twc.toast(NotificationType::Warning, text, window, cx);
                                let redo = again
                                    .iter()
                                    .filter(|a| stale.contains(&a.0))
                                    .cloned()
                                    .collect();
                                twc.upgrade(redo, window, cx);
                            }
                        }),
                    );
                    cx.notify();
                    let _ = window;
                });
                twc.consent(&["UPGRADE"], blocks, &ids, true, done, window, cx);
            })
        };
        let mut ids = Vec::new();
        for (server, params) in &plans {
            match self
                .m
                .start("preview-upgrade", &[*server], params.clone(), &[])
            {
                Ok(j) => ids.extend(j),
                Err(e) => {
                    let text = error_text(self.lang(), &e);
                    self.error(text, window, cx);
                }
            }
        }
        self.batches_push(ids, then);
    }

    /// One server after the other: the next starts only when the one before has finished well,
    /// and a failure stops the line, so that a bad update never reaches every server.
    pub(crate) fn roll_upgrade(
        &mut self,
        mut queue: Vec<(u64, Value, Vec<Value>)>,
        words: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if queue.is_empty() {
            let text = self.tr("rollDone");
            self.toast(NotificationType::Success, text, window, cx);
            return;
        }
        let (server, params, packages) = queue.remove(0);
        let mut p = params;
        p["plan"] = json!(packages);
        let name = self.m.name(server);
        match self.m.start("upgrade", &[server], p, &words) {
            Ok(jobs) => self.batches_push(
                jobs,
                Box::new(move |twc, done, window, cx| {
                    twc.act(server, "updates", json!({}), window, cx);
                    twc.act(server, "overview", json!({}), window, cx);
                    let good = done
                        .iter()
                        .all(|j| j["state"] == "done" && j["error"].is_null() && j["kind"] != "stale-plan");
                    if good {
                        twc.roll_upgrade(queue, words, window, cx);
                    } else {
                        let text = twc.trf("rollStopped", &[("name", name)]);
                        twc.toast(NotificationType::Error, text, window, cx);
                    }
                }),
            ),
            Err(e) => {
                let text = error_text(self.lang(), &e);
                self.error(text, window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn updates_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lang = self.lang();
        let refresh_busy = self.m.is_busy(id, "refresh");
        let controls = ui::row()
            .child(self.action_button(cx, id, "updates", &t(lang, "loadUpdates"), json!({}), true))
            .child(
                ui::button(SharedString::from(format!("refresh-{id}")))
                    .label(self.tr("refreshIndexes"))
                    .loading(refresh_busy)
                    .disabled(refresh_busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let then: Cont = Box::new(move |twc, _, window, cx| {
                            twc.act(id, "updates", json!({}), window, cx)
                        });
                        this.run_refresh(id, then, window, cx);
                    })),
            );
        let mut out = vec![controls.into_any_element()];
        out.extend(self.status_for(
            cx,
            id,
            &["updates", "refresh", "preview-upgrade", "upgrade", "cve"],
        ));
        out.push(self.autoupd_card(id, cx));
        out.extend(self.repo_keys_card(id, cx));
        if let Some(done) = self.m.result(id, "upgrade").cloned() {
            let hint = (done["reboot_required"] == true).then(|| self.tr("reboot"));
            out.push(self.result_card(
                cx,
                &format!("upgrade-{id}"),
                self.tr("upgradeDone"),
                &s(&done, "text"),
                hint,
            ));
        }
        // The list of the last overview is shown at once; "Load" replaces it with a fresh one.
        let cached = || {
            self.m
                .overview
                .get(&id)
                .filter(|o| o.1["updates"].is_array())
                .map(|o| {
                    json!({
                        "packages": o.1["updates"],
                        "reboot_required": o.1["reboot_required"],
                    })
                })
        };
        let from_cache = self.m.result(id, "updates").is_none();
        let Some(result) = self.m.result(id, "updates").cloned().or_else(cached) else {
            return out;
        };
        if from_cache && let Some((at, _)) = self.m.overview.get(&id) {
            out.push(
                ui::muted(cx, format!("{} · {}", stamp(*at), self.tr("fromCheck")))
                    .into_any_element(),
            );
        }
        let packages = list(&result["packages"]);
        if result["reboot_required"] == true {
            out.push(ui::banner(cx, self.tr("reboot"), false).into_any_element());
            out.push(
                ui::row()
                    .child(self.reboot_button(id, "updates", cx))
                    .into_any_element(),
            );
        }
        if packages.is_empty() {
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![ui::muted(cx, self.tr("upToDate")).into_any_element()],
                )
                .into_any_element(),
            );
            return out;
        }
        if packages.iter().any(|p| p["security"] == true) {
            out.push(self.cve_card(id, cx));
        }
        let chosen = self.m.form(id).chosen.clone();
        let names: Vec<String> = packages.iter().map(|p| s(p, "name")).collect();
        let picked: Vec<String> = names
            .iter()
            .filter(|n| chosen.contains(*n))
            .cloned()
            .collect();
        let security: Vec<String> = packages
            .iter()
            .filter(|p| p["security"] == true)
            .map(|p| s(p, "name"))
            .collect();
        let busy = self.m.is_busy(id, "upgrade") || self.m.is_busy(id, "preview-upgrade");
        let button = |key: &str,
                      label: String,
                      plans: Option<Value>,
                      primary: bool,
                      cx: &mut Context<Self>| {
            ui::button(SharedString::from(format!("up-{id}-{key}")))
                .label(label)
                .disabled(busy || plans.is_none())
                .when(primary, |b| b.primary())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(p) = plans.clone() {
                        this.upgrade(vec![(id, p)], window, cx);
                    }
                }))
        };
        let all_but: Vec<String> = names
            .iter()
            .filter(|n| !chosen.contains(*n))
            .cloned()
            .collect();
        let toolbar = ui::row()
            .child(button(
                "all",
                format!("{} ({})", self.tr("installAll"), packages.len()),
                Some(json!({"mode": "all"})),
                true,
                cx,
            ))
            .child(button(
                "sec",
                format!("{} ({})", self.tr("installSecurity"), security.len()),
                (!security.is_empty()).then(|| json!({"mode": "security"})),
                false,
                cx,
            ))
            .child(button(
                "sel",
                format!("{} ({})", self.tr("installSelected"), picked.len()),
                (!picked.is_empty()).then(|| json!({"mode": "selected", "packages": picked})),
                false,
                cx,
            ))
            .child(button(
                "except",
                self.tr("installExcept"),
                (!picked.is_empty() && picked.len() != names.len())
                    .then(|| json!({"mode": "selected", "packages": all_but, "skip": picked})),
                false,
                cx,
            ))
            .child(div().flex_1())
            .child({
                let sec = security.clone();
                ui::button(SharedString::from(format!("tick-sec-{id}")))
                    .label(self.tr("selectSecurity"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.m.form(id).chosen = sec.iter().cloned().collect();
                        cx.notify();
                    }))
            })
            .child(
                ui::button(SharedString::from(format!("clear-{id}")))
                    .label(self.tr("clear"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.m.form(id).chosen.clear();
                        cx.notify();
                    })),
            );
        let rows: Arc<Vec<(String, String, String, bool)>> = Arc::new(
            packages
                .iter()
                .map(|p| {
                    (
                        s(p, "name"),
                        s(p, "old"),
                        s(p, "new"),
                        p["security"] == true,
                    )
                })
                .collect(),
        );
        let count = rows.len();
        // Only the rows in view are built: scrolling stays smooth with thousands of packages.
        let view = gpui::uniform_list(
            SharedString::from(format!("packages-{id}")),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let chosen = this.m.form(id).chosen.clone();
                range
                    .map(|i| {
                        let (name, old, new, security) = rows[i].clone();
                        let n = name.clone();
                        h_flex()
                            .h(px(ROW))
                            .gap_3()
                            .px_1()
                            .items_center()
                            .child(this.checkbox(
                                format!("pkg-{id}-{name}"),
                                chosen.contains(&name),
                                cx,
                                move |this, on| {
                                    let f = this.m.form(id);
                                    if on {
                                        f.chosen.insert(n.clone());
                                    } else {
                                        f.chosen.remove(&n);
                                    }
                                },
                            ))
                            .child(
                                div()
                                    .w(px(220.))
                                    .flex_none()
                                    .truncate()
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .w(px(180.))
                                    .flex_none()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(old),
                            )
                            .child(
                                div()
                                    .w(px(220.))
                                    .flex_none()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(new),
                            )
                            .child(
                                // A slot of its own, so the badges stand in one column.
                                div()
                                    .w(px(86.))
                                    .flex_none()
                                    .flex()
                                    .justify_end()
                                    .when(security, |d| {
                                        d.child(ui::badge("serious", this.tr("security")))
                                    }),
                            )
                    })
                    .collect()
            }),
        )
        .h(px(ROW * count.min(14) as f32));
        out.push(
            ui::card(
                cx,
                None,
                vec![
                    ui::row()
                        .child(ui::chip(
                            cx.theme().primary,
                            format!("{} {}", packages.len(), self.tr("updates")),
                        ))
                        .child(ui::chip(
                            cx.theme().danger,
                            format!("{} {}", security.len(), self.tr("securityUpdates")),
                        ))
                        .when(!picked.is_empty(), |d| {
                            d.child(ui::chip(
                                cx.theme().success,
                                self.trf("ticked", &[("n", picked.len().to_string())]),
                            ))
                        })
                        .into_any_element(),
                    toolbar.into_any_element(),
                    view.into_any_element(),
                ],
            )
            .into_any_element(),
        );
        out
    }

    /// Which security update to install first: CVE numbers, those used in attacks on top.
    /// Security updates by themselves: one button installs the package and switches them on.
    fn autoupd_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("auNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "autoupd", &self.tr("f2bLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["autoupd", "autoupd-on", "autoupd-off"]));
        if let Some(st) = self.m.result(id, "autoupd").cloned() {
            let (active, ours) = (st["active"] == true, st["ours"] == true);
            let mut line = ui::row().child(ui::chip(
                if active { theme.success } else { theme.warning },
                self.tr(if active { "auOn" } else { "auOff" }),
            ));
            if st["reboot_needed"] == true {
                line = line.child(ui::chip(theme.warning, self.tr("reboot")));
            }
            body.push(line.into_any_element());
            let mut buttons = ui::row().gap_2();
            if !active {
                buttons = buttons.child(self.ask_button(
                    format!("autoupd-on-{id}"),
                    self.tr("auTurnOn"),
                    id,
                    "autoupd-on",
                    "UPDATES",
                    json!({}),
                    self.tr("auAskOn"),
                    "autoupd",
                    cx,
                ));
            }
            if ours {
                buttons = buttons.child(self.ask_danger(
                    format!("autoupd-off-{id}"),
                    self.tr("auTurnOff"),
                    id,
                    "autoupd-off",
                    "UPDATES",
                    json!({}),
                    self.tr("auAskOff"),
                    "autoupd",
                    cx,
                ));
            }
            body.push(buttons.into_any_element());
        }
        ui::card(cx, Some(self.tr("auTitle")), body).into_any_element()
    }

    pub(crate) fn cve_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("cveNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "cve", &self.tr("cveRun"), json!({}), false))
                .into_any_element(),
        ];
        if let Some(found) = self.m.result(id, "cve").cloned() {
            let advisories = list(&found["advisories"]);
            if found["catalogue"] != true && !advisories.is_empty() {
                body.push(ui::banner(cx, self.tr("cveNoCatalogue"), false).into_any_element());
            }
            let skipped = found["skipped"].as_u64().unwrap_or(0);
            if skipped > 0 {
                let n = [("n", skipped.to_string())];
                body.push(ui::muted(cx, self.trf("cveSkipped", &n)).into_any_element());
            }
            let rows: Vec<AnyElement> = advisories
                .iter()
                .map(|a| {
                    let exploited = strings(&a["exploited"]);
                    let cves = strings(&a["cves"]);
                    let count = if a["unread"] == true {
                        self.tr("cveUnread")
                    } else {
                        self.trf("cveCount", &[("n", cves.len().to_string())])
                    };
                    // Those used in attacks first; a few numbers are enough to search for.
                    let mut shown = exploited.clone();
                    shown.extend(cves.iter().filter(|c| !exploited.contains(c)).cloned());
                    shown.truncate(exploited.len().max(4));
                    let more = cves.len().saturating_sub(shown.len());
                    let mut numbers = shown.join(", ");
                    if more > 0 {
                        numbers.push_str(&format!(" +{more}"));
                    }
                    v_flex()
                        .w_full()
                        .gap_1()
                        .py_1()
                        .child(
                            ui::row()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().foreground)
                                        .child(s(a, "source")),
                                )
                                .child(ui::muted(cx, count))
                                .when(!exploited.is_empty(), |d| {
                                    d.child(ui::badge("serious", self.tr("cveExploited")))
                                }),
                        )
                        .child(ui::muted(cx, strings(&a["packages"]).join(", ")))
                        .when(!numbers.is_empty(), |d| d.child(ui::muted(cx, numbers)))
                        .into_any_element()
                })
                .collect();
            body.push(
                div()
                    .id(SharedString::from(format!("cve-scroll-{id}")))
                    .w_full()
                    .max_h(px(360.))
                    .overflow_y_scrollbar()
                    .child(v_flex().w_full().pr_4().children(rows))
                    .into_any_element(),
            );
        }
        ui::card(cx, Some(self.tr("cveTitle")), body).into_any_element()
    }
}
