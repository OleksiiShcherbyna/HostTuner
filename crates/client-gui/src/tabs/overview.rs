use super::*;

impl Twc {
    /// The templates as small buttons, where a card would take too much room.
    pub(crate) fn profile_picker(
        &self,
        cx: &mut Context<Self>,
        id: u64,
        locked: bool,
    ) -> AnyElement {
        let current = self
            .m
            .forms
            .get(&id)
            .map_or("common", |f| f.profile.as_str())
            .to_owned();
        ui::row()
            .children(PROFILES.iter().map(|p| {
                let key = (*p).to_owned();
                ui::button(SharedString::from(format!("profile-{id}-{p}")))
                    .label(self.tr(&format!("p_{p}")))
                    .disabled(locked)
                    .when(current == *p, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.m.form(id).profile = key.clone();
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    /// The templates as cards: what the server is for, what HostTuner will and will not do.
    pub(crate) fn profile_cards(
        &self,
        cx: &mut Context<Self>,
        id: u64,
        locked: bool,
    ) -> AnyElement {
        let current = self
            .m
            .forms
            .get(&id)
            .map_or("common", |f| f.profile.as_str())
            .to_owned();
        // (profile, icon, colour)
        let look = |p: &str| -> (&'static str, u32) {
            match p {
                "web" => ("globe", 0x22d3ee),
                "database" => ("database", 0xfbbf24),
                "blockchain" => ("blocks", 0xa78bfa),
                "low-latency" => ("zap", 0xfacc15),
                "files" => ("hard-drive", 0x34d399),
                _ => ("stethoscope", 0x60a5fa),
            }
        };
        let cards = PROFILES.iter().enumerate().map(|(n, p)| {
            let (icon, color) = look(p);
            let color: gpui::Hsla = gpui::rgb(color).into();
            let selected = current == *p;
            let key = (*p).to_owned();
            let tips = (1..=3).map(|i| {
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().mt(px(3.)).child(ui::icon(
                        "check",
                        12.,
                        if selected {
                            color
                        } else {
                            cx.theme().muted_foreground
                        },
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.tr(&format!("pt_{p}_{i}"))),
                    )
            });
            let mut border = if selected { color } else { cx.theme().border };
            if selected {
                border.a = 0.9;
            }
            let mut wash = color;
            wash.a = if selected { 0.08 } else { 0.0 };
            let body = v_flex()
                .id(SharedString::from(format!("tpl-{id}-{p}")))
                .w_full()
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .gap_3()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(border.opacity(0.5))
                .bg(cx.theme().foreground.opacity(0.03))
                .child(div().absolute().inset_0().rounded_lg().bg(wash))
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(ui::icon_tile(icon, color, 40.))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .child(self.tr(&format!("p_{p}"))),
                        )
                        .when(selected, |d| d.child(ui::icon("circle-check", 18., color))),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_sm()
                        .text_color(cx.theme().foreground)
                        .child(self.tr(&format!("pd_{p}"))),
                )
                .child(v_flex().gap_1p5().children(tips))
                .when(!locked, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.border_color(color))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.m.form(id).profile = key.clone();
                            cx.notify();
                        }))
                })
                .when(locked && !selected, |d| d.opacity(0.5));
            div()
                .relative()
                .w(px(290.))
                .min_w(px(270.))
                .flex_1()
                .child(body)
                .with_animation(
                    SharedString::from(format!("tpl-in-{id}-{p}")),
                    Animation::new(Duration::from_millis(320 + 70 * n as u64))
                        .with_easing(gpui::ease_out_quint()),
                    |card, delta| card.opacity(delta).mt(px(14. * (1. - delta))),
                )
        });
        h_flex()
            .gap_3()
            .flex_wrap()
            .items_stretch()
            .children(cards)
            .into_any_element()
    }

    pub(crate) fn overview_tab(
        &mut self,
        id: u64,
        server: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let job = self.m.job(id, "overview").cloned().unwrap_or(Value::Null);
        let busy = self.m.is_busy(id, "overview");
        // Until there is a full result, show the parts that have arrived.
        let early = busy && !job["partial"]["scan"].is_null();
        let value = self.m.overview.get(&id).map(|o| o.1.clone()).or_else(|| {
            early.then(|| {
                let mut v = job["partial"].clone();
                v["partial"] = json!(true);
                v
            })
        });
        let checked = server["checked"].as_u64().unwrap_or(0);
        let head = ui::row()
            .child(self.action_button(cx, id, "overview", &self.tr("check"), json!({}), true))
            .child(ui::muted(
                cx,
                if value.is_some() {
                    stamp(checked)
                } else {
                    self.tr("checkHint")
                },
            ))
            .into_any_element();
        let mut out = vec![head];
        out.extend(self.failure(cx, id, "overview"));
        out.extend(self.progress(cx, id, "overview"));
        let Some(o) = value else {
            if !busy {
                out.push(
                    ui::card(
                        cx,
                        None,
                        vec![ui::muted(cx, self.tr("notChecked")).into_any_element()],
                    )
                    .into_any_element(),
                );
            }
            return out;
        };
        let partial = o["partial"] == true;
        if partial {
            out.push(ui::muted(cx, self.tr("partialNote")).into_any_element());
        }
        let audit = list(&o["audit"]);
        let count = |level: &str| audit.iter().filter(|a| a["severity"] == level).count();
        let updates = list(&o["updates"]);
        let waiting = if o["updates"].is_array() {
            Some(updates.len() as u64)
        } else {
            o["update_count"].as_u64()
        };
        let security = o["security_count"]
            .as_u64()
            .unwrap_or_else(|| updates.iter().filter(|u| u["security"] == true).count() as u64);
        let unknown = if partial { "…" } else { "?" };
        let audited = !audit.is_empty() || !partial;
        let (bad, warn, good) = (cx.theme().danger, cx.theme().warning, cx.theme().success);
        // The score of this check, and how it moved since the one before.
        let score = o["score"].as_i64();
        let delta = match (score, o["score_prev"].as_i64()) {
            (Some(now), Some(before)) if now != before => Some(now - before),
            _ => None,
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
        let verdict = match score {
            Some(n) if n >= 85 => self.tr("scoreGood"),
            Some(n) if n >= 60 => self.tr("scoreOk"),
            Some(_) => self.tr("scoreBad"),
            None => self.tr("scoreWait"),
        };
        let problems = count("problem");
        let warnings = count("warn");
        let mut glow = score_color;
        glow.a = 0.12;
        let hero = h_flex()
            .w_full()
            .gap_x_8()
            .gap_y_4()
            .p_5()
            .flex_wrap()
            .items_center()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(gpui::linear_gradient(
                120.,
                gpui::linear_color_stop(glow, 0.),
                gpui::linear_color_stop(cx.theme().sidebar, 0.7),
            ))
            .child(
                v_flex()
                    .gap_1()
                    .w(px(190.))
                    .flex_none()
                    .child(ui::label(cx, self.tr("score")))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_end()
                            .child(
                                div()
                                    .text_size(px(56.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .line_height(gpui::relative(1.))
                                    .text_color(score_color)
                                    .child(
                                        score.map_or_else(|| unknown.to_owned(), |n| n.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .pb_1()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("/100"),
                            ),
                    )
                    .child(
                        // Twenty small segments: filled up to the score.
                        h_flex()
                            .mt_1()
                            .w_full()
                            .gap_0p5()
                            .children((0..20).map(|i| {
                                let filled =
                                    score.is_some_and(|n| (i + 1) * 5 <= n.clamp(0, 100) + 2);
                                div().h(px(8.)).flex_1().rounded_sm().bg(if filled {
                                    score_color
                                } else {
                                    cx.theme().border
                                })
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(260.))
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .text_xl()
                            .font_weight(gpui::FontWeight::LIGHT)
                            .text_color(cx.theme().foreground)
                            .child(verdict),
                    )
                    .child(
                        ui::row()
                            .child(ui::chip(
                                if problems > 0 { bad } else { good },
                                format!("{} {}", problems, self.tr("problems").to_lowercase()),
                            ))
                            .child(ui::chip(
                                if warnings > 0 { warn } else { good },
                                format!("{} {}", warnings, self.tr("warnings").to_lowercase()),
                            ))
                            .when_some(delta, |r, d| {
                                r.child(ui::chip(
                                    if d > 0 { good } else { bad },
                                    format!("{d:+} {}", self.tr("sinceCheck")),
                                ))
                            }),
                    )
                    .child({
                        let scan = &o["scan"];
                        let fact = |label: String, value: String, cx: &Context<Self>| {
                            v_flex()
                                .w(px(150.))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .text_color(cx.theme().foreground)
                                        .child(value),
                                )
                        };
                        let virt = if s(scan, "virtualization").is_empty() {
                            self.tr("no")
                        } else {
                            s(scan, "virtualization")
                        };
                        h_flex()
                            .mt_1()
                            .gap_x_4()
                            .gap_y_2()
                            .flex_wrap()
                            .child(fact(self.tr("system"), s(scan, "os"), cx))
                            .child(fact(
                                self.tr("cpu"),
                                format!(
                                    "{} × {}",
                                    scan["cpu_count"].as_u64().unwrap_or(0),
                                    s(scan, "cpu_model")
                                ),
                                cx,
                            ))
                            .child(fact(
                                self.tr("memory"),
                                gib(scan["memory_total_kib"].as_u64().unwrap_or(0)),
                                cx,
                            ))
                            .child(fact(self.tr("virt"), virt, cx))
                    }),
            );
        out.push(hero.into_any_element());

        let todo = Todo {
            problems: audited.then_some((problems, warnings)),
            updates: waiting,
            security,
            reboot: o["reboot_required"] == true,
            services: o["services"].as_array().map(|a| a.len() as u64),
            failed: strings(&o["failed"]),
        };
        out.push(self.todo_card(id, todo, cx));
        out.push(self.score_history(id, cx));
        let certs = list(&o["certs"]);
        if !certs.is_empty() {
            let rows: Vec<AnyElement> = certs
                .iter()
                .map(|c| {
                    let days = c["days_left"].as_i64().unwrap_or(0);
                    let color = if days <= 7 {
                        bad
                    } else if days <= 21 {
                        warn
                    } else {
                        good
                    };
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(ui::icon("lock", 14., color))
                        .child(div().flex_1().text_sm().child(s(c, "name")))
                        .child(ui::chip(
                            color,
                            if days < 0 {
                                self.tr("expiredCert")
                            } else {
                                format!("{days} {}", self.tr("days"))
                            },
                        ))
                        .into_any_element()
                })
                .collect();
            out.push(ui::card(cx, Some(self.tr("certsTitle")), rows).into_any_element());
        }

        let rank = |a: &Value| match a["severity"].as_str() {
            Some("problem") => 0,
            Some("warn") => 1,
            Some("info") => 2,
            _ => 3,
        };
        let mut sorted = audit.clone();
        sorted.sort_by_key(rank);
        let notes_key = format!("notes-{id}");
        let notes_open = self.open.contains(&notes_key);
        let noted = sorted
            .iter()
            .filter(|a| !matches!(a["severity"].as_str(), Some("problem" | "warn")))
            .count();
        let mut findings: Vec<AnyElement> = sorted
            .iter()
            .filter(|a| matches!(a["severity"].as_str(), Some("problem" | "warn")) || notes_open)
            .map(|a| {
                let action = (a["fix"].as_str().is_some() || a["fix"] == true).then(|| {
                    ui::button(SharedString::from(format!("fix-{id}-{}", s(a, "text"))))
                        .primary()
                        .label(self.tr("fix"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.tab = TABS.iter().position(|t| *t == "security").unwrap_or(0);
                            this.act(id, "fixes", json!({}), window, cx);
                        }))
                        .into_any_element()
                });
                let (title, why) = tw_client::i18n::audit_text(self.lang(), a)
                    .unwrap_or_else(|| (s(a, "text"), s(a, "area")));
                ui::finding(cx, &s(a, "severity"), &title, Some(why), action).into_any_element()
            })
            .collect();
        if problems + warnings == 0 && audited {
            findings.insert(
                0,
                ui::callout(cx, good, self.tr("allGood")).into_any_element(),
            );
        }
        if noted > 0 {
            findings.push(
                ui::button(SharedString::from(format!("notes-toggle-{id}")))
                    .ghost()
                    .label(if notes_open {
                        self.tr("hideNotes")
                    } else {
                        self.trf("infoNotes", &[("n", noted.to_string())])
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(&notes_key) {
                            this.open.insert(notes_key.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let scan = &o["scan"];
        let rows = vec![
            (self.tr("system"), s(scan, "os")),
            (
                self.tr("kernel"),
                format!("{} ({})", s(scan, "kernel"), s(scan, "architecture")),
            ),
            (
                self.tr("cpu"),
                format!(
                    "{} × {}",
                    scan["cpu_count"].as_u64().unwrap_or(0),
                    s(scan, "cpu_model")
                ),
            ),
            (
                self.tr("memory"),
                gib(scan["memory_total_kib"].as_u64().unwrap_or(0)),
            ),
            (
                self.tr("virt"),
                if s(scan, "virtualization").is_empty() {
                    self.tr("no")
                } else {
                    s(scan, "virtualization")
                },
            ),
            (self.tr("disks"), real_disks(&strings(&scan["disks"]))),
        ];
        let firewall = self.firewall_block(&s(scan, "firewall"), cx);
        let (interfaces, virtual_count) = real_interfaces(&strings(&scan["interfaces"]));
        let ports_open = self.open.contains(&format!("ports-{id}"));
        let muted_color = cx.theme().muted_foreground;
        let mut network = ui::row().gap_1();
        for name in &interfaces {
            network = network.child(ui::chip(cx.theme().primary, name.clone()));
        }
        if virtual_count > 0 {
            network = network.child(ui::chip(
                muted_color,
                self.trf("virtualN", &[("n", virtual_count.to_string())]),
            ));
        }
        // Port, program, and whether the whole network can reach it.
        let mut by_port: Vec<(u64, String, bool)> = Vec::new();
        for l in list(&o["scan"]["listener_queues"]) {
            let port = l["port"].as_u64().unwrap_or(0);
            let who = s(&l, "process");
            let address = s(&l, "address");
            let local = address.starts_with("127.") || address == "::1";
            match by_port.iter_mut().find(|e| e.0 == port && e.1 == who) {
                Some(e) => e.2 &= local,
                None => by_port.push((port, who, local)),
            }
        }
        by_port.sort_by_key(|e| (e.2, e.0));
        let open_count = by_port.iter().filter(|e| !e.2).count();
        let mut port_chips = ui::row().gap_1();
        for (port, who, local) in by_port
            .iter()
            .take(if ports_open { usize::MAX } else { 12 })
        {
            let text = if who.is_empty() {
                port.to_string()
            } else {
                format!("{port} {who}")
            };
            port_chips = port_chips.child(ui::chip(if *local { muted_color } else { warn }, text));
        }
        let mut system = vec![
            ui::pairs(cx, rows).into_any_element(),
            ui::divider(cx).into_any_element(),
            ui::section(cx, self.tr("firewall")).into_any_element(),
            firewall,
            ui::divider(cx).into_any_element(),
            ui::section(cx, self.tr("network")).into_any_element(),
            network.into_any_element(),
            ui::divider(cx).into_any_element(),
            ui::section(cx, self.tr("ports")).into_any_element(),
            port_chips.into_any_element(),
        ];
        system.insert(
            10,
            ui::muted(
                cx,
                self.trf(
                    "portsSummary",
                    &[
                        ("open", open_count.to_string()),
                        ("all", by_port.len().to_string()),
                    ],
                ),
            )
            .into_any_element(),
        );
        if by_port.len() > 12 {
            system.push(
                ui::button(SharedString::from(format!("ports-toggle-{id}")))
                    .ghost()
                    .label(if ports_open {
                        self.tr("collapse")
                    } else {
                        self.trf("moreItems", &[("n", (by_port.len() - 12).to_string())])
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let key = format!("ports-{id}");
                        if !this.open.remove(&key) {
                            this.open.insert(key);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let audit_card = ui::card(cx, Some(self.tr("toFix")), {
            let mut c = findings;
            c.push(ui::muted(cx, self.tr("serverText")).into_any_element());
            c
        });
        out.push(
            h_flex()
                .w_full()
                .gap_3()
                .items_start()
                .flex_wrap()
                .child(div().flex_1().min_w(px(320.)).child(audit_card))
                .child(div().w(px(340.)).flex_none().child(ui::card(
                    cx,
                    Some(self.tr("system")),
                    system,
                )))
                .into_any_element(),
        );
        out
    }

    /// The firewall as a status and a short table of rules, whatever `ufw status` printed; text
    /// of another firewall is shown as it is.
    fn firewall_block(&self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let (good, bad) = (cx.theme().success, cx.theme().warning);
        let text = text.trim();
        let Some(status) = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("Status:"))
            .map(|v| v.trim().to_lowercase())
        else {
            return if text.is_empty() {
                ui::muted(cx, self.tr("fwNone")).into_any_element()
            } else {
                ui::pre(cx, text.to_owned()).into_any_element()
            };
        };
        let on = status == "active";
        let action = |a: &str| match a.split_whitespace().next().unwrap_or("") {
            "ALLOW" => self.tr("fwActAllow"),
            "DENY" => self.tr("fwActDeny"),
            "REJECT" => self.tr("fwActReject"),
            "LIMIT" => self.tr("fwActLimit"),
            other => other.to_owned(),
        };
        let mut rules: Vec<Vec<String>> = Vec::new();
        for line in text.lines().skip_while(|l| !l.starts_with("--")).skip(1) {
            let cols: Vec<&str> = line
                .split("  ")
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect();
            let [to, act, from] = cols[..] else { continue };
            // The IPv6 twin of a rule says the same thing a second time.
            if to.ends_with("(v6)") {
                continue;
            }
            let from = if from == "Anywhere" {
                self.tr("fwAnywhere")
            } else {
                from.to_owned()
            };
            rules.push(vec![to.to_owned(), action(act), from]);
        }
        let mut body = vec![
            ui::row()
                .child(ui::chip(
                    if on { good } else { bad },
                    self.tr(if on { "fwOnS" } else { "fwOffS" }),
                ))
                .child(ui::muted(
                    cx,
                    self.trf("fwRules", &[("n", rules.len().to_string())]),
                ))
                .into_any_element(),
        ];
        if !rules.is_empty() {
            body.push(
                ui::table(
                    cx,
                    vec![
                        self.tr("fwColTo"),
                        self.tr("fwColAction"),
                        self.tr("fwColFrom"),
                    ],
                    rules,
                )
                .into_any_element(),
            );
        }
        v_flex().gap_2().children(body).into_any_element()
    }

    /// What waits for the person, most pressing first, each with the way there.
    pub(crate) fn todo_card(&mut self, id: u64, todo: Todo, cx: &mut Context<Self>) -> AnyElement {
        let (bad, warn, info) = (cx.theme().danger, cx.theme().warning, cx.theme().primary);
        // (icon, colour, what, why, tab)
        let mut items: Vec<(&str, gpui::Hsla, String, String, &'static str)> = Vec::new();
        let n = |v: u64| [("n", v.to_string())];
        if !todo.failed.is_empty() {
            items.push((
                "triangle-alert",
                bad,
                self.trf("todoFailed", &n(todo.failed.len() as u64)),
                todo.failed.join(", "),
                "services",
            ));
        }
        if let Some((problems, warnings)) = todo.problems
            && problems + warnings > 0
        {
            items.push((
                "shield-check",
                if problems > 0 { bad } else { warn },
                self.trf("todoSecurity", &n((problems + warnings) as u64)),
                self.tr("todoSecurityWhy"),
                "security",
            ));
        }
        if let Some(waiting) = todo.updates.filter(|w| *w > 0) {
            items.push((
                "download",
                if todo.security > 0 { bad } else { warn },
                self.trf("todoUpdates", &n(waiting)),
                self.trf("securityN", &n(todo.security)),
                "updates",
            ));
        }
        if let Some(count) = todo.services.filter(|c| *c > 0) {
            items.push((
                "server",
                warn,
                self.trf("todoServices", &n(count)),
                self.tr("svcWait"),
                "services",
            ));
        }
        if todo.reboot {
            items.push((
                "refresh-cw",
                warn,
                self.tr("todoReboot"),
                self.tr("rebootNote"),
                "history",
            ));
        }
        let cleanable = self.m.result(id, "disk").map(|d| {
            list(&d["cleanable"])
                .iter()
                .filter_map(|c| c["bytes"].as_u64())
                .sum::<u64>()
        });
        match cleanable {
            Some(bytes) if bytes > 100_000_000 => items.push((
                "hard-drive",
                info,
                self.trf("todoClean", &[("size", human(bytes))]),
                self.tr("todoCleanWhy"),
                "disk",
            )),
            Some(_) => {}
            None => items.push((
                "hard-drive",
                info,
                self.tr("todoLook"),
                self.tr("todoLookWhy"),
                "disk",
            )),
        }
        let rows: Vec<AnyElement> = items
            .into_iter()
            .map(|(icon, color, what, why, tab)| {
                h_flex()
                    .w_full()
                    .gap_3()
                    .py_1()
                    .items_center()
                    .child(ui::icon_tile(icon, color, 34.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child(what),
                            )
                            .child(ui::muted(cx, why)),
                    )
                    // There is nowhere to send them for a reboot: the button is here.
                    .when(tab == "history", |d| {
                        d.child(self.reboot_button(id, "todo", cx))
                    })
                    .when(tab != "history", |d| {
                        d.child(
                            ui::button(SharedString::from(format!("todo-{id}-{tab}")))
                                .small()
                                .label(self.tr("open"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.tab = TABS.iter().position(|t| *t == tab).unwrap_or(0);
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        ui::card(cx, Some(self.tr("todoTitle")), rows).into_any_element()
    }

    /// The score over the last checks: a bar each, or one line when it never moved.
    pub(crate) fn score_history(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let points = tw_client::watch::series(&tw_client::state::config_dir(), id);
        let mut scored: Vec<(u64, u64)> = points
            .iter()
            .filter_map(|p| p.score.map(|v| (p.t, v as u64)))
            .collect();
        scored.drain(..scored.len().saturating_sub(40));
        let title = Some(self.tr("trendTitle"));
        let (Some(first), Some(last)) = (scored.first().copied(), scored.last().copied()) else {
            let body = vec![ui::muted(cx, self.tr("trendNeed")).into_any_element()];
            return ui::card(cx, title, body).into_any_element();
        };
        let low = scored.iter().map(|p| p.1).min().unwrap_or(0);
        let high = scored.iter().map(|p| p.1).max().unwrap_or(0);
        let values = [
            ("n", scored.len().to_string()),
            ("score", last.1.to_string()),
            ("low", low.to_string()),
            ("high", high.to_string()),
            ("date", stamp(first.0)),
        ];
        let body: Vec<AnyElement> = if low == high {
            vec![ui::muted(cx, self.trf("trendSame", &values)).into_any_element()]
        } else {
            let theme = cx.theme().clone();
            let bars =
                h_flex()
                    .w_full()
                    .h(px(90.))
                    .items_end()
                    .gap_1()
                    .children(scored.iter().map(|(_, score)| {
                        let color = match score {
                            85.. => theme.success,
                            60.. => theme.warning,
                            _ => theme.danger,
                        };
                        v_flex()
                            .flex_1()
                            .max_w(px(28.))
                            .h_full()
                            .justify_end()
                            .items_center()
                            .when(scored.len() <= 16, |d| {
                                d.child(ui::muted(cx, score.to_string()).text_xs())
                            })
                            .child(
                                div()
                                    .w_full()
                                    .h(px(*score.min(&100) as f32 * 0.7))
                                    .rounded_sm()
                                    .bg(color),
                            )
                    }));
            vec![
                ui::muted(cx, self.trf("trendRange", &values)).into_any_element(),
                bars.into_any_element(),
                h_flex()
                    .justify_between()
                    .child(ui::muted(cx, stamp(first.0)).text_xs())
                    .child(ui::muted(cx, stamp(last.0)).text_xs())
                    .into_any_element(),
            ]
        };
        ui::card(cx, title, body).into_any_element()
    }

    pub(crate) fn history_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "history", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["history", "rollback", "fix-rollback"]));
        let changes = self
            .m
            .result(id, "history")
            .cloned()
            .or_else(|| self.m.overview.get(&id).map(|o| o.1["history"].clone()))
            .map(|v| list(&v));
        let Some(changes) = changes else { return out };
        if changes.is_empty() {
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![ui::muted(cx, self.tr("noHistory")).into_any_element()],
                )
                .into_any_element(),
            );
            return out;
        }
        let rows: Vec<AnyElement> = changes
            .iter()
            .map(|c| {
                let state = s(c, "state");
                let undoable =
                    ["applied", "confirmed", "rollback_failed"].contains(&state.as_str());
                let (kind, change) = (
                    if s(c, "kind") == "Fix" { "fix" } else { "net" },
                    s(c, "id"),
                );
                h_flex()
                    .gap_3()
                    .py_1()
                    .items_center()
                    .child(
                        div()
                            .w(px(160.))
                            .flex_none()
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(stamp(c["unix_time"].as_u64().unwrap_or(0))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(cx.theme().foreground)
                            .child(strings(&c["what"]).join(", ")),
                    )
                    .child(ui::badge(if undoable { "good" } else { "" }, state))
                    .when(undoable, |d| {
                        d.child(
                            ui::button(SharedString::from(format!("undo-{id}-{change}")))
                                .danger()
                                .label(self.tr("undo"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.rollback(id, kind, &change, window, cx)
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        out.push(ui::card(cx, Some(self.tr("history")), rows).into_any_element());
        out
    }

    pub(crate) fn report_tab(
        &mut self,
        id: u64,
        server: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let profile = self.m.form(id).profile.clone();
        let report = self.m.result(id, "report").cloned();
        let host = s(server, "host");
        let mut head = vec![
            ui::muted(cx, self.tr("reportNote")).into_any_element(),
            ui::row()
                .child(self.profile_picker(cx, id, false))
                .into_any_element(),
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "report",
                    &self.tr("makeReport"),
                    json!({"profile": profile}),
                    true,
                ))
                .when_some(report, |d, r| {
                    let html = s(&r, "html");
                    let markdown = s(&r, "markdown");
                    let name = host.clone();
                    d.child(
                        ui::button(SharedString::from(format!("save-report-{id}")))
                            .icon(ui::icon("download", 14., cx.theme().foreground))
                            .label(self.tr("download"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.save_report(&host, "html", html.as_bytes(), window, cx)
                            })),
                    )
                    .child(
                        ui::button(SharedString::from(format!("save-pdf-{id}")))
                            .icon(ui::icon("download", 14., cx.theme().foreground))
                            .label(self.tr("downloadPdf"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let pdf = tw_client::pdf::from_markdown(&markdown);
                                this.save_report(&name, "pdf", &pdf, window, cx)
                            })),
                    )
                })
                .into_any_element(),
        ];
        head.extend(self.status_for(cx, id, &["report"]));
        let mut out = vec![ui::card(cx, Some(self.tr("report")), head).into_any_element()];
        // The same report, read here: rendered Markdown in a box that scrolls and folds.
        if let Some(markdown) = self
            .m
            .result(id, "report")
            .map(|r| s(r, "markdown"))
            .filter(|m| !m.is_empty())
        {
            let hidden_key = format!("report-hidden-{id}");
            let hidden = self.open.contains(&hidden_key);
            let toggle = ui::row()
                .child(ui::heading(cx, self.tr("reportView")))
                .child(div().flex_1())
                .child(
                    ui::button(SharedString::from(format!("report-fold-{id}")))
                        .ghost()
                        .label(self.tr(if hidden { "reportShow" } else { "reportHide" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open.remove(&hidden_key) {
                                this.open.insert(hidden_key.clone());
                            }
                            cx.notify();
                        })),
                )
                .into_any_element();
            let mut body = vec![toggle];
            if !hidden {
                body.push(
                    div()
                        .id(SharedString::from(format!("report-scroll-{id}")))
                        .w_full()
                        .max_h(px(620.))
                        .overflow_y_scrollbar()
                        .px_2()
                        .child(gpui_component::text::TextView::markdown(
                            SharedString::from(format!("report-md-{id}")),
                            markdown,
                        ))
                        .into_any_element(),
                );
            }
            out.push(ui::card(cx, None, body).into_any_element());
        }
        for action in ["latency", "node"] {
            let mut body = vec![
                self.action_button(
                    cx,
                    id,
                    if action == "latency" {
                        "latency"
                    } else {
                        "node"
                    },
                    &self.tr("run"),
                    json!({}),
                    false,
                )
                .into_any_element(),
            ];
            body.extend(self.status_for(cx, id, &[action]));
            if let Some(r) = self.m.result(id, action) {
                body.push(ui::pre(cx, s(r, "text")).into_any_element());
            }
            out.push(ui::card(cx, Some(self.tr(action)), body).into_any_element());
        }
        out
    }

    /// Writes the report into the Downloads folder.
    pub(crate) fn save_report(
        &mut self,
        host: &str,
        extension: &str,
        content: &[u8],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = tw_client::ssh::home().join("Downloads");
        let day = &stamp(tw_client::state::now())[..10];
        let safe: String = host
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = dir.join(format!("tunewright-{safe}-{day}.{extension}"));
        let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, content));
        match written {
            Ok(()) => {
                let text = format!("{}", path.display());
                self.toast(NotificationType::Success, text, window, cx);
            }
            Err(e) => self.error(format!("{}: {e}", path.display()), window, cx),
        }
    }
}
