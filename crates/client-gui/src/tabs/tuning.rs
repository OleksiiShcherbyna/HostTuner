use super::*;

impl Twc {
    pub(crate) fn tune_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let form = self.m.form(id);
        let (profile, applied, measured_after, finished, needs_confirm) = (
            form.profile.clone(),
            form.applied.clone(),
            form.measured_after,
            form.finished,
            form.needs_confirm,
        );
        let plan = self
            .m
            .result(id, "plan")
            .filter(|p| s(p, "profile") == profile)
            .cloned();
        let pending = self
            .m
            .pending()
            .iter()
            .any(|p| p["server"] == id && p["kind"] == "net");
        let expired = applied.is_some() && needs_confirm && !pending;
        let has_baseline = plan
            .as_ref()
            .is_some_and(|p| !p["baseline"].is_null() && p["baseline"] != false)
            || (self.m.result(id, "measure").is_some() && applied.is_none());
        let comparison = self.m.result(id, "compare").cloned();
        let items = plan.as_ref().map(|p| list(&p["items"])).unwrap_or_default();
        let stage = if comparison.is_some() && applied.is_some() || measured_after {
            5
        } else if applied.is_some() {
            if pending { 3 } else { 4 }
        } else if !items.is_empty() {
            if has_baseline { 2 } else { 1 }
        } else {
            0
        };
        let steps = ui::stepper(
            cx,
            (1..=6)
                .map(|n| {
                    let text = self.tr(&format!("s{n}"));
                    // The circles carry the numbers.
                    text.split_once(". ")
                        .map_or(text.clone(), |(_, rest)| rest.to_owned())
                })
                .collect(),
            stage,
        );
        let mut out = vec![steps.into_any_element()];
        let cards = self.profile_cards(cx, id, applied.is_some());
        let show_plan = self.action_button(
            cx,
            id,
            "plan",
            &self.trf("showPlanFor", &[("name", self.tr(&format!("p_{profile}")))]),
            json!({"profile": profile}),
            true,
        );
        out.insert(
            1,
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .max_w(px(760.))
                .child(self.tr("tuneIntro"))
                .into_any_element(),
        );
        out.push(ui::label(cx, self.tr("pickTemplate")).into_any_element());
        out.push(cards);
        out.push(if applied.is_some() {
            ui::muted(cx, self.tr("templateLocked")).into_any_element()
        } else {
            show_plan.into_any_element()
        });
        out.extend(self.status_for(cx, id, &["plan", "measure", "apply", "compare"]));
        if let Some(plan) = &plan {
            let body: Vec<AnyElement> = if items.is_empty() {
                vec![ui::text(cx, self.tr("emptyPlan")).into_any_element()]
            } else {
                let header = vec![
                    self.tr("setting"),
                    self.tr("change"),
                    self.tr("why"),
                    self.tr("risk"),
                ];
                let rows = items
                    .iter()
                    .map(|i| {
                        let reboot = if i["reboot_required"] == true {
                            format!(" ({})", self.tr("needsReboot"))
                        } else {
                            String::new()
                        };
                        vec![
                            format!("{}{reboot}", s(i, "key")),
                            format!("{} → {}", s(i, "current"), s(i, "proposed")),
                            s(i, "summary"),
                            s(i, "risk"),
                        ]
                    })
                    .collect();
                vec![ui::table(cx, header, rows).into_any_element()]
            };
            let mut body = body;
            let key = format!("plan-text-{id}");
            let open = self.open.contains(&key);
            body.push(
                ui::button(SharedString::from(format!("plan-text-btn-{id}")))
                    .ghost()
                    .label(if open {
                        self.tr("collapse")
                    } else {
                        self.tr("fullPlan")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(&key) {
                            this.open.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if open {
                body.push(ui::pre(cx, s(plan, "text")).into_any_element());
            }
            out.push(ui::card(cx, None, body).into_any_element());
        }
        if let Some(plan) = &plan
            && applied.is_none()
            && !items.is_empty()
        {
            let reboot = items.iter().any(|i| i["reboot_required"] == true);
            let pins = strings(&plan["pins"]);
            let profile_a = profile.clone();
            let measure_busy = self.m.is_busy(id, "measure");
            let apply_busy = self.m.is_busy(id, "apply");
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![
                        ui::muted(
                            cx,
                            self.tr(if has_baseline {
                                "hasBaseline"
                            } else {
                                "noBaseline"
                            }),
                        )
                        .into_any_element(),
                        ui::row()
                            .child(
                                ui::button(SharedString::from(format!("measure-before-{id}")))
                                    .label(self.tr("measureBefore"))
                                    .when(!has_baseline, |b| b.primary())
                                    .disabled(measure_busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.measure(id, false, window, cx)
                                    })),
                            )
                            .child(
                                ui::button(SharedString::from(format!("apply-plan-{id}")))
                                    .primary()
                                    .label(self.tr("applyPlan"))
                                    .disabled(!has_baseline || apply_busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_plan(
                                            id,
                                            profile_a.clone(),
                                            pins.clone(),
                                            reboot,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .into_any_element(),
                    ],
                )
                .into_any_element(),
            );
        }
        if expired {
            out.push(
                ui::row()
                    .child(ui::banner(
                        cx,
                        self.trf("expired", &[("id", applied.clone().unwrap_or_default())]),
                        true,
                    ))
                    .child(
                        ui::button(SharedString::from(format!("to-history-{id}")))
                            .label(self.tr("t_history"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let f = this.m.form(id);
                                f.applied = None;
                                f.needs_confirm = false;
                                this.tab = TABS.iter().position(|t| *t == "history").unwrap_or(0);
                                this.act(id, "history", json!({}), window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        } else if let Some(change) = applied.clone() {
            let measure_busy = self.m.is_busy(id, "measure");
            let change_r = change.clone();
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![
                        ui::text(cx, self.trf("applied", &[("id", change)])).into_any_element(),
                        ui::row()
                            .child(
                                ui::button(SharedString::from(format!("measure-after-{id}")))
                                    .primary()
                                    .label(self.tr("measureAfter"))
                                    .disabled(pending || measure_busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.measure(id, true, window, cx)
                                    })),
                            )
                            .child(
                                ui::button(SharedString::from(format!("keep-{id}")))
                                    .label(self.tr("keep"))
                                    .disabled(pending)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let f = this.m.form(id);
                                        f.applied = None;
                                        f.measured_after = false;
                                        f.finished = true;
                                        let text = this.tr("kept");
                                        this.toast(NotificationType::Success, text, window, cx);
                                    })),
                            )
                            .child(
                                ui::button(SharedString::from(format!("rollback-net-{id}")))
                                    .danger()
                                    .label(self.tr("rollback"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.rollback(id, "net", &change_r, window, cx)
                                    })),
                            )
                            .into_any_element(),
                    ],
                )
                .into_any_element(),
            );
        }
        if let Some(c) = &comparison
            && (measured_after
                || finished
                || (applied.is_none() && plan.as_ref().is_some_and(|p| !p["baseline"].is_null())))
        {
            if applied.is_none() && !measured_after && !finished {
                out.push(
                    self.action_button(cx, id, "compare", &self.tr("compare"), json!({}), false)
                        .into_any_element(),
                );
            }
            out.push(self.comparison_card(cx, c));
        } else if applied.is_none() && plan.as_ref().is_some_and(|p| !p["baseline"].is_null()) {
            out.push(
                self.action_button(cx, id, "compare", &self.tr("compare"), json!({}), false)
                    .into_any_element(),
            );
        }
        out
    }

    pub(crate) fn comparison_card(&self, cx: &mut Context<Self>, data: &Value) -> AnyElement {
        let mut metrics: Vec<(String, String, f64, f64)> = vec![(
            "CPU".into(),
            "ops/s".into(),
            num(&data["before"], "operations_per_second"),
            num(&data["after"], "operations_per_second"),
        )];
        for tool in list(&data["after"]["tools"]) {
            let Some(old) = list(&data["before"]["tools"])
                .into_iter()
                .find(|x| x["tool"] == tool["tool"] && x["target"] == tool["target"])
            else {
                continue;
            };
            if tool["stats"].is_null() || old["stats"].is_null() {
                continue;
            }
            let name = s(&tool, "tool");
            metrics.push((
                name.clone(),
                s(&tool["stats"], "unit"),
                num(&old["stats"], "median"),
                num(&tool["stats"], "median"),
            ));
            for p in ["95", "99"] {
                let key = format!("median_p{p}_us");
                if let (Some(a), Some(b)) =
                    (old["stats"][&key].as_f64(), tool["stats"][&key].as_f64())
                {
                    metrics.push((format!("{name} p{p}"), "µs".into(), a, b));
                }
            }
        }
        let tiles: Vec<AnyElement> = metrics
            .into_iter()
            .map(|(name, unit, before, after)| {
                let max = before.max(after).max(1e-9);
                let change = if before != 0.0 {
                    (after - before) / before * 100.0
                } else {
                    0.0
                };
                let verdict = data["verdicts"][&name].as_str().unwrap_or_default();
                let (kind, icon, key) = match verdict {
                    "better" => ("good", "▲", "better"),
                    "worse" => ("critical", "▼", "worse"),
                    "no difference" => ("", "=", "nodiff"),
                    "" => ("", "", ""),
                    _ => ("warn", "?", "unconfirmed"),
                };
                let line = |label: String, value: f64, color: gpui::Hsla, cx: &App| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(50.))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(ui::meter(cx, (value / max) as f32, color)),
                        )
                        .child(
                            div()
                                .w(px(90.))
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(format!("{value:.2}")),
                        )
                };
                v_flex()
                    .gap_2()
                    .p_3()
                    .w(px(330.))
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        ui::row()
                            .child(
                                div()
                                    .min_w_0()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(name),
                            )
                            .child(ui::muted(cx, unit))
                            .child(div().flex_1())
                            .when(!key.is_empty(), |d| {
                                d.child(ui::badge(kind, format!("{icon} {}", self.tr(key))))
                            }),
                    )
                    .child(line(
                        self.tr("before"),
                        before,
                        cx.theme().muted_foreground,
                        cx,
                    ))
                    .child(line(self.tr("after"), after, cx.theme().primary, cx))
                    .child(ui::muted(cx, format!("{change:+.1}%")))
                    .into_any_element()
            })
            .collect();
        let mut body = vec![ui::row().children(tiles).into_any_element()];
        let issues = strings(&data["issues"]);
        if !issues.is_empty() {
            body.push(
                ui::banner(
                    cx,
                    format!("{}\n{}", self.tr("notes"), issues.join("\n")),
                    false,
                )
                .into_any_element(),
            );
        }
        ui::card(cx, Some(self.tr("s6")), body).into_any_element()
    }

    pub(crate) fn measure(
        &mut self,
        id: u64,
        after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = vec![Block::Banner(self.tr("measureWarn"))];
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                if jobs.first().is_none_or(|j| j["state"] != "done") {
                    return;
                }
                if after {
                    twc.m.form(id).measured_after = true;
                    twc.act(id, "compare", json!({}), window, cx);
                } else {
                    let profile = twc.m.form(id).profile.clone();
                    twc.act(id, "plan", json!({"profile": profile}), window, cx);
                }
            });
            twc.run(
                "measure",
                &[id],
                json!({"after": after}),
                &words,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(&["MEASURE"], blocks, &[id], false, done, window, cx);
    }

    pub(crate) fn apply_plan(
        &mut self,
        id: u64,
        profile: String,
        pins: Vec<String>,
        reboot: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = vec![
            Block::Pre(pins.join("\n")),
            Block::Banner(self.tr("applyWarn")),
        ];
        let words: &[&str] = if reboot {
            &["APPLY", "WITH REBOOT"]
        } else {
            &["APPLY"]
        };
        let done: Done = Box::new(move |twc, typed, window, cx| {
            let (profile_c, pins_c) = (profile.clone(), pins.clone());
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                let Some(job) = jobs.first() else { return };
                if job["state"] == "done" {
                    let f = twc.m.form(id);
                    f.applied = job["result"]["id"].as_str().map(str::to_owned);
                    f.needs_confirm = job["result"]["needs_confirm"] == true;
                    f.measured_after = false;
                    f.finished = false;
                    twc.m.jobs.remove(&(id, "compare".to_owned()));
                } else {
                    let profile = profile_c.clone();
                    twc.act(id, "plan", json!({"profile": profile}), window, cx);
                }
            });
            twc.run(
                "apply",
                &[id],
                json!({"profile": profile, "pins": pins_c, "reboot": reboot}),
                &typed,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(words, blocks, &[id], true, done, window, cx);
    }

    pub(crate) fn kernel_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let profile = self
            .kernel_profile
            .get(&id)
            .copied()
            .unwrap_or("low-latency");
        let mut out = vec![
            ui::callout(cx, cx.theme().warning, self.tr("krWhy")).into_any_element(),
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "kernel-check",
                    &self.tr("krCheck"),
                    json!({}),
                    true,
                ))
                .child(self.action_button(
                    cx,
                    id,
                    "kernel-status",
                    &self.tr("krStatus"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &["kernel-check", "kernel-status", "kernel-template"],
        ));
        for (action, title) in [("kernel-check", "krCheck"), ("kernel-status", "krStatus")] {
            if let Some(r) = self.m.result(id, action) {
                out.push(
                    ui::card(
                        cx,
                        Some(self.tr(title)),
                        vec![ui::pre(cx, s(r, "text")).into_any_element()],
                    )
                    .into_any_element(),
                );
            }
        }
        let picker = ui::row()
            .gap_1()
            .children(tw_client::actions::PROFILES.map(|p| {
                ui::button(SharedString::from(format!("kr-prof-{id}-{p}")))
                    .label(self.tr(&format!("p_{p}")))
                    .when(profile == p, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.kernel_profile.insert(id, p);
                        cx.notify();
                    }))
            }));
        let mut body = vec![
            picker.into_any_element(),
            self.action_button(
                cx,
                id,
                "kernel-template",
                &self.tr("krTemplate"),
                json!({"profile": profile}),
                false,
            )
            .into_any_element(),
        ];
        if let Some(r) = self.m.result(id, "kernel-template") {
            body.push(ui::pre(cx, s(r, "text")).into_any_element());
        }
        out.push(ui::card(cx, None, body).into_any_element());
        out.push(ui::muted(cx, self.tr("krCli")).into_any_element());
        out
    }
}
