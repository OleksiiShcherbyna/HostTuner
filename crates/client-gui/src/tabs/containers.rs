use super::*;

impl Twc {
    pub(crate) fn container_action(
        &mut self,
        id: u64,
        name: String,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (word, warn) = match verb {
            "start" => ("START", "cStartWarn"),
            "stop" => ("STOP", "cStopWarn"),
            _ => ("RESTART", "cRestartWarn"),
        };
        let blocks = vec![Block::Pre(name.clone()), Block::Text(self.tr(warn))];
        let action: &'static str = match verb {
            "start" => "docker-start",
            "stop" => "docker-stop",
            _ => "docker-restart",
        };
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                twc.act(id, "docker", json!({}), window, cx);
            });
            twc.run(
                action,
                &[id],
                json!({"name": name}),
                &words,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(&[word], blocks, &[id], verb != "start", done, window, cx);
    }

    pub(crate) fn containers_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            ui::muted(cx, self.tr("containersIntro")).into_any_element(),
            self.action_button(cx, id, "docker", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &[
                "docker",
                "docker-start",
                "docker-stop",
                "docker-restart",
                "docker-plan",
                "docker-remove",
                "compose-show",
                "compose-save",
                "compose-apply",
                "compose-update",
                "compose-restart",
                "compose-back",
            ],
        ));
        let Some(r) = self.m.result(id, "docker").cloned() else {
            return out;
        };
        if let Some(error) = r["error"].as_str() {
            out.push(
                ui::banner(cx, format!("{} {error}", self.tr("dockerNone")), false)
                    .into_any_element(),
            );
            return out;
        }
        let items = list(&r["items"]);
        if items.is_empty() {
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![ui::muted(cx, self.tr("noContainers")).into_any_element()],
                )
                .into_any_element(),
            );
        }
        let shown_logs = self.logs_for.get(&id).cloned();
        let busy = self.m.any_busy(id);
        let filter = self.cont_filter.get(&id).copied().unwrap_or("all");
        let search = match self.cont_search.get(&id) {
            Some(i) => i.clone(),
            None => {
                let hint = self.tr("cSearch");
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
                cx.subscribe_in(
                    &input,
                    window,
                    |_, _, event: &gpui_component::input::InputEvent, _, cx| {
                        if matches!(event, gpui_component::input::InputEvent::Change) {
                            cx.notify();
                        }
                    },
                )
                .detach();
                self.cont_search.insert(id, input.clone());
                input
            }
        };
        let needle = search.read(cx).value().trim().to_lowercase();
        let running_count = items.iter().filter(|c| s(c, "state") == "running").count();
        let counts = [
            ("all", "cAll", items.len()),
            ("running", "cRunning", running_count),
            ("stopped", "cStopped", items.len() - running_count),
        ];
        let tabs = ui::row().gap_1().children(counts.map(|(key, label, n)| {
            ui::button(SharedString::from(format!("cf-{id}-{key}")))
                .label(format!("{} · {n}", self.tr(label)))
                .when(filter == key, |b| b.outline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.cont_filter.insert(id, key);
                    cx.notify();
                }))
        }));
        out.push(
            ui::row()
                .child(tabs)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.))
                        .child(Input::new(&search).small()),
                )
                .into_any_element(),
        );
        let usage = self
            .m
            .result(id, "docker-usage")
            .map(list)
            .unwrap_or_default();
        if !usage.is_empty() {
            out.push(
                ui::row()
                    .child(ui::muted(cx, self.tr("dkUsage")))
                    .children(usage.iter().filter_map(|u| {
                        let kind = u[0].as_str()?;
                        let key = format!("du_{kind}");
                        let label = self.tr(&key);
                        Some(ui::chip(
                            cx.theme().primary,
                            format!(
                                "{} {}",
                                if label == key { kind.to_owned() } else { label },
                                u[1].as_str()?
                            ),
                        ))
                    }))
                    .into_any_element(),
            );
        }
        if let Some(card) = self.removal_card(id, cx) {
            out.push(card);
        }
        if let Some(card) = self.compose_editor(id, window, cx) {
            out.push(card);
        }
        // Rows by compose project; containers started on their own come last.
        let mut groups: std::collections::BTreeMap<(bool, String), Vec<AnyElement>> =
            Default::default();
        for c in &items {
            let name = s(c, "name");
            let running = s(c, "state") == "running";
            if (filter == "running" && !running)
                || (filter == "stopped" && running)
                || (!needle.is_empty()
                    && !name.to_lowercase().contains(&needle)
                    && !s(c, "project").to_lowercase().contains(&needle)
                    && !s(c, "image").to_lowercase().contains(&needle))
            {
                continue;
            }
            let dot = if running {
                cx.theme().success
            } else if s(c, "state") == "restarting" {
                cx.theme().warning
            } else {
                cx.theme().muted_foreground
            };
            let (n1, n2, n3, n4) = (name.clone(), name.clone(), name.clone(), name.clone());
            let logs_open = shown_logs.as_deref() == Some(name.as_str());
            let buttons = h_flex()
                .gap_1()
                .flex_none()
                .child(
                    ui::button(SharedString::from(format!("c-logs-{id}-{name}")))
                        .ghost()
                        .when(logs_open, |b| b.outline())
                        .label(self.tr("logsBtn"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.logs_for.get(&id).is_some_and(|n| *n == n1) {
                                this.logs_for.remove(&id);
                                cx.notify();
                            } else {
                                this.logs_for.insert(id, n1.clone());
                                this.act(
                                    id,
                                    "docker-logs",
                                    json!({"name": n1, "tail": 300}),
                                    window,
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    ui::button(SharedString::from(format!("c-restart-{id}-{name}")))
                        .ghost()
                        .label(self.tr("cRestart"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.container_action(id, n2.clone(), "restart", window, cx)
                        })),
                )
                .child({
                    let n5 = name.clone();
                    ui::button(SharedString::from(format!("c-del-{id}-{name}")))
                        .ghost()
                        .danger()
                        .label(self.tr("cDelete"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.removing.insert(id, (n5.clone(), false, false));
                            this.act(id, "docker-plan", json!({"name": n5}), window, cx);
                        }))
                })
                .child(if running {
                    ui::button(SharedString::from(format!("c-stop-{id}-{name}")))
                        .ghost()
                        .danger()
                        .label(self.tr("cStop"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.container_action(id, n3.clone(), "stop", window, cx)
                        }))
                } else {
                    ui::button(SharedString::from(format!("c-start-{id}-{name}")))
                        .outline()
                        .label(self.tr("cStart"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.container_action(id, n4.clone(), "start", window, cx)
                        }))
                });
            let cell = |w: f32, text: String, cx: &Context<Self>| {
                div()
                    .w(px(w))
                    .flex_none()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
            };
            let cpu = c["cpu"]
                .as_f64()
                .map_or("—".to_owned(), |v| format!("{v:.1}%"));
            let mem = s(c, "memory_usage");
            let mem = mem.split(" / ").next().unwrap_or_default().to_owned();
            let project = s(c, "project");
            groups
                .entry((project.is_empty(), project))
                .or_default()
                .push(
                    v_flex()
                        .w_full()
                        .border_b_1()
                        .border_color(cx.theme().border.opacity(0.5))
                        .child(
                            h_flex()
                                .w_full()
                                .gap_3()
                                .px_2()
                                .py_2()
                                .items_center()
                                .flex_wrap()
                                .hover(|d| d.bg(cx.theme().list_hover))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w(px(220.))
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div().size(px(8.)).flex_none().rounded_full().bg(dot),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(cx.theme().foreground)
                                                        .child(name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(s(c, "image")),
                                                ),
                                        ),
                                )
                                .child(cell(130., s(c, "status"), cx))
                                .child(cell(56., cpu, cx))
                                .child(cell(76., mem, cx))
                                .child(cell(150., s(c, "ports"), cx))
                                .child(buttons),
                        )
                        .when(logs_open, |d| {
                            let body = match (
                                self.m.result(id, "docker-logs"),
                                self.m.failed(id, "docker-logs"),
                            ) {
                                (Some(done), _) => ui::log(cx, &s(done, "text")).into_any_element(),
                                (None, Some(job)) => {
                                    ui::banner(cx, s(job, "error"), true).into_any_element()
                                }
                                _ => ui::muted(cx, self.tr("fmReading")).into_any_element(),
                            };
                            let (r1, r2) = (name.clone(), name.clone());
                            d.child(
                                v_flex()
                                    .gap_2()
                                    .px_2()
                                    .pb_3()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(cx.theme().foreground)
                                                    .child(
                                                        self.trf(
                                                            "logsOf",
                                                            &[("name", name.clone())],
                                                        ),
                                                    ),
                                            )
                                            .child(
                                                ui::button(SharedString::from(format!(
                                                    "c-lr-{id}-{r1}"
                                                )))
                                                .ghost()
                                                .label(self.tr("refresh"))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.act(
                                                            id,
                                                            "docker-logs",
                                                            json!({"name": r1, "tail": 300}),
                                                            window,
                                                            cx,
                                                        )
                                                    },
                                                )),
                                            )
                                            .child(
                                                ui::button(SharedString::from(format!(
                                                    "c-lc-{id}-{r2}"
                                                )))
                                                .ghost()
                                                .label(self.tr("collapse"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.logs_for.remove(&id);
                                                    cx.notify();
                                                })),
                                            ),
                                    )
                                    .child(body),
                            )
                        })
                        .into_any_element(),
                );
        }
        if groups.is_empty() && !items.is_empty() {
            let body = vec![ui::muted(cx, self.tr("cNone")).into_any_element()];
            out.push(ui::card(cx, None, body).into_any_element());
        }
        for ((alone, project), rows) in groups {
            let members: Vec<&Value> = items
                .iter()
                .filter(|c| s(c, "project") == project)
                .collect();
            let up = members
                .iter()
                .filter(|c| s(c, "state") == "running")
                .count();
            let cpu: f64 = members.iter().filter_map(|c| c["cpu"].as_f64()).sum();
            let key = format!("cgroup-{id}-{project}");
            // A search opens every group, so a match is never hidden.
            let folded = self.open.contains(&key) && needle.is_empty();
            let colour = if up == members.len() {
                cx.theme().success
            } else if up == 0 {
                cx.theme().muted_foreground
            } else {
                cx.theme().warning
            };
            let title = if alone {
                self.tr("cAlone")
            } else {
                project.clone()
            };
            let head = h_flex()
                .id(SharedString::from(format!("cg-{id}-{project}")))
                .w_full()
                .gap_3()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open.remove(&key) {
                        this.open.insert(key.clone());
                    }
                    cx.notify();
                }))
                .child(ui::icon(
                    if folded {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    14.,
                    cx.theme().muted_foreground,
                ))
                .child(ui::icon_tile(
                    if alone { "box" } else { "layers" },
                    colour,
                    30.,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child(title),
                )
                .child(ui::muted(cx, format!("CPU {cpu:.1}%")))
                .child(ui::chip(
                    colour,
                    self.trf(
                        "cUp",
                        &[("up", up.to_string()), ("all", members.len().to_string())],
                    ),
                ))
                .into_any_element();
            let mut body = vec![head];
            if !folded {
                if !alone {
                    body.push(self.compose_buttons(id, &project, cx));
                }
                body.push(v_flex().w_full().children(rows).into_any_element());
            }
            out.push(ui::card(cx, None, body).into_any_element());
        }
        // Advice about limits and health checks, once, below the list.
        match self.m.result(id, "containers").cloned() {
            Some(r) => {
                let advice = strings(&r["advice"]);
                if !advice.is_empty() {
                    let body = advice
                        .iter()
                        .map(|a| ui::finding(cx, "warn", a, None, None).into_any_element())
                        .collect();
                    out.push(ui::card(cx, Some(self.tr("advice")), body).into_any_element());
                }
            }
            None => out.push(
                self.action_button(cx, id, "containers", &self.tr("advice"), json!({}), false)
                    .into_any_element(),
            ),
        }
        out.push(self.imgscan_card(id, cx));
        out
    }

    /// Known serious vulnerabilities of the images that containers use, found by Trivy.
    fn imgscan_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("isNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "imgs", &self.tr("isList"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["imgs", "imgscan"]));
        if let Some(r) = self.m.result(id, "imgs").cloned() {
            for image in strings(&r["images"]) {
                body.push(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .child(image.clone()),
                        )
                        .child(self.action_button(
                            cx,
                            id,
                            "imgscan",
                            &self.tr("isScan"),
                            json!({"image": image}),
                            false,
                        ))
                        .into_any_element(),
                );
            }
        }
        if let Some(r) = self.m.result(id, "imgscan").cloned() {
            body.push(ui::divider(cx).into_any_element());
            body.push(
                ui::row()
                    .child(ui::text(cx, s(&r, "image")))
                    .child(ui::chip(
                        theme.danger,
                        format!("{} critical", r["critical"]),
                    ))
                    .child(ui::chip(theme.warning, format!("{} high", r["high"])))
                    .child(ui::chip(
                        theme.success,
                        self.trf("isFixable", &[("n", r["fixable"].to_string())]),
                    ))
                    .into_any_element(),
            );
            for f in list(&r["top"]) {
                let fixed = s(&f, "fixed");
                let detail = format!(
                    "{} {} → {}  {}",
                    s(&f, "package"),
                    s(&f, "installed"),
                    if fixed.is_empty() {
                        "—".to_owned()
                    } else {
                        fixed
                    },
                    s(&f, "title")
                );
                let level = if s(&f, "severity") == "CRITICAL" {
                    "problem"
                } else {
                    "warn"
                };
                body.push(
                    ui::finding(cx, level, &s(&f, "id"), Some(detail), None).into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("isTitle")), body).into_any_element()
    }

    /// What removing a container would take, with the choices, once the plan has been read.
    pub(crate) fn removal_card(&mut self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, volumes, image) = self.removing.get(&id).cloned()?;
        let plan = self
            .m
            .result(id, "docker-plan")
            .filter(|r| s(&r["plan"], "name") == name)
            .cloned();
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::heading(cx, self.trf("delTitle", &[("name", name.clone())])).into_any_element(),
            ui::muted(cx, self.tr("delIntro")).into_any_element(),
        ];
        let Some(plan) = plan else {
            match self.m.failed(id, "docker-plan") {
                Some(job) => body.push(ui::banner(cx, s(job, "error"), true).into_any_element()),
                None => body.push(ui::muted(cx, self.tr("delLoading")).into_any_element()),
            }
            body.push(self.cancel_removal(id, cx));
            return Some(ui::card(cx, None, body).into_any_element());
        };
        if plan["plan"]["running"] == true {
            body.push(ui::callout(cx, theme.warning, self.tr("delRunning")).into_any_element());
        }
        let own = list(&plan["volumes"]);
        if own.is_empty() {
            body.push(ui::muted(cx, self.tr("delNoVolumes")).into_any_element());
        } else {
            body.push(
                self.checkbox(format!("del-vol-{id}"), volumes, cx, move |this, on| {
                    if let Some(e) = this.removing.get_mut(&id) {
                        e.1 = on;
                    }
                })
                .label(self.trf("delVolumes", &[("n", own.len().to_string())]))
                .into_any_element(),
            );
            body.push(
                ui::muted(
                    cx,
                    own.iter()
                        .map(|m| format!("{} → {}", s(m, "name"), s(m, "destination")))
                        .collect::<Vec<_>>()
                        .join("   "),
                )
                .into_any_element(),
            );
        }
        for m in list(&plan["plan"]["mounts"]) {
            let who = strings(&m["shared_with"]);
            if s(&m, "kind") == "volume" && !who.is_empty() {
                body.push(
                    ui::muted(
                        cx,
                        self.trf(
                            "delShared",
                            &[("name", s(&m, "name")), ("who", who.join(", "))],
                        ),
                    )
                    .into_any_element(),
                );
            } else if s(&m, "kind") == "bind" {
                body.push(
                    ui::muted(
                        cx,
                        self.trf(
                            "delBind",
                            &[("path", s(&m, "source")), ("dest", s(&m, "destination"))],
                        ),
                    )
                    .into_any_element(),
                );
            }
        }
        let image_name = s(&plan["plan"], "image");
        if plan["image_removable"] == true {
            body.push(
                self.checkbox(format!("del-img-{id}"), image, cx, move |this, on| {
                    if let Some(e) = this.removing.get_mut(&id) {
                        e.2 = on;
                    }
                })
                .label(self.trf("delImage", &[("name", image_name.clone())]))
                .into_any_element(),
            );
        } else {
            body.push(
                ui::muted(
                    cx,
                    self.trf(
                        "delImageShared",
                        &[
                            ("name", image_name),
                            (
                                "who",
                                strings(&plan["plan"]["image_shared_with"]).join(", "),
                            ),
                        ],
                    ),
                )
                .into_any_element(),
            );
        }
        let n = name.clone();
        let summary = {
            let mut lines = vec![format!("container {name}")];
            if volumes {
                lines.extend(own.iter().map(|m| format!("volume {}", s(m, "name"))));
            }
            if image && plan["image_removable"] == true {
                lines.push(format!("image {}", s(&plan["plan"], "image")));
            }
            lines.join("\n")
        };
        body.push(
            ui::row()
                .child(
                    ui::button(SharedString::from(format!("del-go-{id}")))
                        .danger()
                        .label(self.tr("delGo"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.finish_removal(
                                id,
                                n.clone(),
                                volumes,
                                image,
                                summary.clone(),
                                window,
                                cx,
                            )
                        })),
                )
                .child(self.cancel_removal(id, cx))
                .into_any_element(),
        );
        Some(ui::card(cx, None, body).into_any_element())
    }

    pub(crate) fn cancel_removal(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        ui::button(SharedString::from(format!("del-cancel-{id}")))
            .label(self.tr("delCancel"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.removing.remove(&id);
                cx.notify();
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_removal(
        &mut self,
        id: u64,
        name: String,
        volumes: bool,
        image: bool,
        summary: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = vec![Block::Pre(summary), Block::Text(self.tr("delIntro"))];
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                twc.removing.remove(&id);
                twc.act(id, "docker", json!({}), window, cx);
            });
            twc.run(
                "docker-remove",
                &[id],
                json!({"name": name, "volumes": volumes, "image": image}),
                &words,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(&["REMOVE"], blocks, &[id], true, done, window, cx);
    }
}
