use super::*;

impl Twc {
    pub(crate) fn diag_inputs(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<InputState>) {
        if let Some(pair) = self.diag.get(&id) {
            return pair.clone();
        }
        let seconds = cx.new(|cx| InputState::new(window, cx).default_value("5"));
        let peer = cx.new(|cx| InputState::new(window, cx).placeholder("db.internal:5432"));
        self.diag.insert(id, (seconds.clone(), peer.clone()));
        (seconds, peer)
    }

    pub(crate) fn diagnose_system_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (seconds, peer) = self.diag_inputs(id, window, cx);
        let busy = self.m.is_busy(id, "diagnose");
        let run = {
            let (seconds, peer) = (seconds.clone(), peer.clone());
            ui::button(SharedString::from(format!("run-diagnose-{id}")))
                .primary()
                .loading(busy)
                .disabled(busy)
                .label(self.tr("run"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let secs: u64 = seconds.read(cx).value().trim().parse().unwrap_or(5);
                    let peer = peer.read(cx).value().trim().to_owned();
                    this.act(
                        id,
                        "diagnose",
                        json!({"seconds": secs.clamp(1, 60), "peer": peer}),
                        window,
                        cx,
                    );
                }))
        };
        let controls = ui::card(
            cx,
            None,
            vec![
                ui::row()
                    .items_end()
                    .child(
                        v_flex()
                            .gap_1()
                            .w(px(150.))
                            .child(ui::muted(cx, self.tr("seconds")))
                            .child(Input::new(&seconds).small()),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .flex_1()
                            .child(ui::muted(cx, self.tr("peer")))
                            .child(Input::new(&peer).small()),
                    )
                    .child(run)
                    .into_any_element(),
            ],
        );
        let mut out = vec![controls.into_any_element()];
        out.extend(self.status_for(cx, id, &["diagnose"]));
        let Some(d) = self.m.result(id, "diagnose").cloned() else {
            return out;
        };
        let hot = |value: f64, warn: f64, cx: &App| {
            if value >= warn {
                cx.theme().danger
            } else {
                cx.theme().primary
            }
        };
        let busy_pct = num(&d, "cpu_busy_percent");
        let io = num(&d, "iowait_percent");
        let steal = num(&d, "steal_percent");
        let avail = num(&d, "memory_available_percent");
        let mut tiles = ui::row()
            .child(ui::tile(
                cx,
                format!("{busy_pct:.0}%"),
                self.tr("cpuBusy"),
                Some(((busy_pct / 100.0) as f32, hot(busy_pct, 85.0, cx))),
            ))
            .child(ui::tile(
                cx,
                format!("{io:.1}%"),
                self.tr("iowait"),
                Some(((io / 100.0) as f32, hot(io, 10.0, cx))),
            ))
            .child(ui::tile(
                cx,
                format!("{steal:.1}%"),
                self.tr("steal"),
                Some(((steal / 100.0) as f32, hot(steal, 5.0, cx))),
            ))
            .child(ui::tile(
                cx,
                format!("{avail:.0}%"),
                self.tr("memFree"),
                Some((
                    (avail / 100.0) as f32,
                    if avail < 10.0 {
                        cx.theme().danger
                    } else {
                        cx.theme().primary
                    },
                )),
            ));
        if let Some(r) = d["tcp_retransmit_percent"].as_f64() {
            tiles = tiles.child(ui::tile(cx, format!("{r:.2}%"), self.tr("retrans"), None));
        }
        out.push(tiles.into_any_element());
        let findings = list(&d["findings"]);
        let mut body: Vec<AnyElement> = if findings.is_empty() {
            vec![ui::muted(cx, self.tr("nothing")).into_any_element()]
        } else {
            findings
                .iter()
                .map(|x| {
                    ui::finding(
                        cx,
                        &s(x, "level").to_lowercase(),
                        &s(x, "text"),
                        Some(format!("{} · {}", s(x, "area"), s(x, "next"))),
                        None,
                    )
                    .into_any_element()
                })
                .collect()
        };
        if d["peer"].is_object() {
            let p = &d["peer"];
            let ms = |k: &str| p[k].as_f64().map_or("—".to_owned(), |v| format!("{v:.2}"));
            body.push(
                ui::text(
                    cx,
                    format!(
                        "{}: {} ms ±{} ms, {}/{} ✗",
                        s(p, "address"),
                        ms("median_ms"),
                        ms("jitter_ms"),
                        p["failed"],
                        p["attempts"]
                    ),
                )
                .into_any_element(),
            );
        }
        out.push(ui::card(cx, Some(self.tr("findings")), body).into_any_element());

        let bars = |cx: &App, rows: Vec<(String, f64, String)>| -> Div2 {
            let max = rows.iter().map(|r| r.1).fold(1e-9, f64::max);
            v_flex()
                .gap_1()
                .children(rows.into_iter().map(|(label, value, text)| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(170.))
                                .flex_none()
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().foreground)
                                .child(label),
                        )
                        .child(div().flex_1().child(ui::meter(
                            cx,
                            (value / max) as f32,
                            cx.theme().primary,
                        )))
                        .child(
                            div()
                                .w(px(90.))
                                .flex_none()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(text),
                        )
                }))
        };
        let mut cards = Vec::new();
        let top_cpu = list(&d["top_cpu"]);
        if !top_cpu.is_empty() {
            let rows = top_cpu
                .iter()
                .map(|p| {
                    (
                        format!("{} ({})", s(p, "name"), p["pid"]),
                        num(p, "cpu_percent"),
                        format!("{:.0}%", num(p, "cpu_percent")),
                    )
                })
                .collect();
            cards.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(ui::card(
                        cx,
                        Some(self.tr("topCpu")),
                        vec![bars(cx, rows).into_any_element()],
                    ))
                    .into_any_element(),
            );
        }
        let top_mem = list(&d["top_memory"]);
        if !top_mem.is_empty() {
            let rows = top_mem
                .iter()
                .map(|p| {
                    (
                        format!("{} ({})", s(p, "name"), p["pid"]),
                        num(p, "rss_mib"),
                        format!("{:.0} MiB", num(p, "rss_mib")),
                    )
                })
                .collect();
            cards.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(ui::card(
                        cx,
                        Some(self.tr("topMem")),
                        vec![bars(cx, rows).into_any_element()],
                    ))
                    .into_any_element(),
            );
        }
        if !cards.is_empty() {
            out.push(
                h_flex()
                    .gap_4()
                    .items_start()
                    .children(cards)
                    .into_any_element(),
            );
        }
        let containers = list(&d["top_containers"]);
        if !containers.is_empty() {
            let rows = containers
                .iter()
                .map(|c| {
                    let throttled = num(c, "throttled_percent");
                    let extra = if throttled > 0.0 {
                        format!(" · {throttled:.0}% {}", self.tr("throttled"))
                    } else {
                        String::new()
                    };
                    (
                        s(c, "id"),
                        num(c, "cpu_percent"),
                        format!("{:.0}%{extra}", num(c, "cpu_percent")),
                    )
                })
                .collect();
            out.push(
                ui::card(
                    cx,
                    Some(self.tr("topContainers")),
                    vec![bars(cx, rows).into_any_element()],
                )
                .into_any_element(),
            );
        }
        let disks = list(&d["disks"]);
        if !disks.is_empty() {
            let header = vec![
                self.tr("device"),
                "IOPS".into(),
                self.tr("waitMs"),
                self.tr("busy"),
            ];
            let rows = disks
                .iter()
                .map(|x| {
                    vec![
                        s(x, "name"),
                        format!("{:.0}", num(x, "iops")),
                        format!("{:.1}", num(x, "wait_ms")),
                        format!("{:.0}", num(x, "busy_percent")),
                    ]
                })
                .collect();
            out.push(
                ui::card(
                    cx,
                    Some(self.tr("disks")),
                    vec![ui::table(cx, header, rows).into_any_element()],
                )
                .into_any_element(),
            );
        }
        out
    }

    /// The diagnosis tab: the sampling of the server, then the network tools.
    pub(crate) fn diagnose_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = self.diagnose_system_tab(id, window, cx);
        out.extend(self.tools_card(id, window, cx));
        out
    }

    pub(crate) fn tools_card(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (tool, record, reverse) = self
            .tool_pick
            .get(&id)
            .copied()
            .unwrap_or(("ping", "A", false));
        let (target, port) = match self.tool_inputs.get(&id) {
            Some(p) => p.clone(),
            None => {
                let (a, b) = (self.tr("toolTarget"), self.tr("toolPort"));
                let pair = (
                    cx.new(|cx| InputState::new(window, cx).placeholder(a)),
                    cx.new(|cx| InputState::new(window, cx).placeholder(b)),
                );
                self.tool_inputs.insert(id, pair.clone());
                pair
            }
        };
        let busy = self.m.is_busy(id, "nettool");
        let chips = ui::row().gap_1().children(TOOLS.map(|name| {
            ui::button(SharedString::from(format!("tool-{id}-{name}")))
                .label(self.tr(&format!("tool_{name}")))
                .when(tool == name, |b| b.primary())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tool_pick.insert(id, (name, record, reverse));
                    cx.notify();
                }))
        }));
        let needs_port = matches!(tool, "port" | "tls" | "iperf3");
        let mut inputs = ui::row()
            .items_end()
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(Input::new(&target).small()),
            )
            .when(needs_port, |r| {
                r.child(div().w(px(100.)).child(Input::new(&port).small()))
            });
        if tool == "dig" {
            inputs = inputs.children(RECORDS.map(|rec| {
                ui::button(SharedString::from(format!("rec-{id}-{rec}")))
                    .label(rec)
                    .when(record == rec, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tool_pick.insert(id, (tool, rec, reverse));
                        cx.notify();
                    }))
            }));
        }
        if tool == "iperf3" {
            inputs = inputs.child(self.checkbox(
                format!("iperf-rev-{id}"),
                reverse,
                cx,
                move |this, on| {
                    this.tool_pick.insert(id, (tool, record, on));
                },
            ));
            inputs = inputs.child(ui::muted(cx, self.tr("toolReverse")));
        }
        let run = {
            let (target, port) = (target.clone(), port.clone());
            ui::button(SharedString::from(format!("tool-run-{id}")))
                .primary()
                .loading(busy)
                .disabled(busy)
                .label(self.tr("toolRun"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let host = target.read(cx).value().trim().to_owned();
                    let number: Option<u64> = port.read(cx).value().trim().parse().ok();
                    this.act(
                        id,
                        "nettool",
                        json!({
                            "tool": tool, "target": host, "port": number,
                            "record": record, "seconds": 5, "reverse": reverse,
                        }),
                        window,
                        cx,
                    );
                }))
        };
        let mut body = vec![
            ui::muted(cx, self.tr("toolsNote")).into_any_element(),
            chips.into_any_element(),
            ui::muted(cx, self.tr(&format!("th_{tool}"))).into_any_element(),
            inputs.child(run).into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["nettool"]));
        if let Some(r) = self.m.result(id, "nettool").cloned() {
            if let Some(pkg) = r["missing"].as_str().map(str::to_owned) {
                let p = pkg.clone();
                body.push(
                    ui::row()
                        .child(ui::callout(
                            cx,
                            cx.theme().warning,
                            self.trf("toolMissing", &[("pkg", pkg.clone())]),
                        ))
                        .child(
                            ui::button(SharedString::from(format!("tool-install-{id}")))
                                .small()
                                .primary()
                                .label(self.trf("toolInstall", &[("pkg", pkg)]))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.install_programs(vec![id], vec![p.clone()], window, cx)
                                })),
                        )
                        .into_any_element(),
                );
            } else {
                body.push(ui::pre(cx, s(&r, "text")).into_any_element());
            }
        }
        vec![ui::card(cx, Some(self.tr("toolsTitle")), body).into_any_element()]
    }
}
