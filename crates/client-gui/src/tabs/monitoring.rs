use super::*;
use std::collections::HashMap;

impl Twc {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn graph_card(
        &self,
        cx: &mut Context<Self>,
        icon: &str,
        color: gpui::Hsla,
        title: String,
        now: String,
        legend: Vec<(gpui::Hsla, String)>,
        chart: AnyElement,
    ) -> AnyElement {
        v_flex()
            .flex_1()
            .min_w(px(340.))
            .gap_3()
            .p_4()
            .rounded_lg()
            .bg(cx.theme().foreground.opacity(0.03))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(ui::icon_tile(icon, color, 32.))
                    .child(
                        v_flex()
                            .flex_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::LIGHT)
                                    .text_color(cx.theme().foreground)
                                    .child(now),
                            ),
                    )
                    .children(
                        legend
                            .into_iter()
                            .map(|(c, name)| ui::chip(c, name).into_any_element()),
                    ),
            )
            .child(chart)
            .into_any_element()
    }

    /// The history kept on the server by its own timer: the last hours, a day or a week.
    /// Heat, fans, video cards and what each container takes: the rest of what a machine feels.
    fn hardware_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("hwNote")).into_any_element(),
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "hardware",
                    &self.tr("f2bLoad"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["hardware"]));
        if let Some(r) = self.m.result(id, "hardware").cloned() {
            let (temps, fans, gpus, boxes) = (
                list(&r["temperatures"]),
                list(&r["fans"]),
                list(&r["gpus"]),
                list(&r["containers"]),
            );
            if temps.is_empty() && fans.is_empty() && gpus.is_empty() && boxes.is_empty() {
                body.push(ui::muted(cx, self.tr("hwNone")).into_any_element());
            }
            let sub = |cx: &mut Context<Self>, key: &str| {
                ui::muted(cx, self.tr(key)).text_xs().into_any_element()
            };
            if !temps.is_empty() {
                body.push(sub(cx, "hwTemps"));
                body.push(
                    ui::bars(
                        cx,
                        temps
                            .iter()
                            .take(8)
                            .map(|t| {
                                let c = t["celsius"].as_f64().unwrap_or(0.0);
                                let limit = t["limit"].as_f64().unwrap_or(100.0).max(1.0);
                                let share = (c / limit).clamp(0.0, 1.0);
                                let color = if share >= 0.9 {
                                    theme.danger
                                } else if share >= 0.75 {
                                    theme.warning
                                } else {
                                    theme.success
                                };
                                (
                                    format!("{} · {}", s(t, "chip"), s(t, "label")),
                                    share as f32,
                                    format!("{c:.0} °C"),
                                    color,
                                )
                            })
                            .collect(),
                    )
                    .into_any_element(),
                );
            }
            if !fans.is_empty() {
                body.push(sub(cx, "hwFans"));
                body.push(
                    ui::row()
                        .flex_wrap()
                        .children(fans.iter().map(|f| {
                            ui::chip(
                                theme.muted_foreground,
                                format!(
                                    "{} · {} rpm",
                                    s(f, "label"),
                                    f["rpm"].as_u64().unwrap_or(0)
                                ),
                            )
                        }))
                        .into_any_element(),
                );
            }
            if !gpus.is_empty() {
                body.push(sub(cx, "hwGpus"));
                body.push(
                    ui::bars(
                        cx,
                        gpus.iter()
                            .map(|g| {
                                let load = g["load"].as_f64().unwrap_or(0.0);
                                let used = g["memory_used_mib"].as_u64().unwrap_or(0);
                                let total = g["memory_total_mib"].as_u64().unwrap_or(0);
                                (
                                    s(g, "name"),
                                    (load / 100.0) as f32,
                                    format!(
                                        "{load:.0}% · {used}/{total} MiB · {:.0} °C",
                                        g["celsius"].as_f64().unwrap_or(0.0)
                                    ),
                                    theme.primary,
                                )
                            })
                            .collect(),
                    )
                    .into_any_element(),
                );
            }
            // The names Docker gives a container nobody named say nothing; the image does.
            let images: HashMap<String, String> = self
                .series
                .get(&id)
                .map(|x| {
                    x.links
                        .iter()
                        .filter(|l| !l.image.is_empty())
                        .map(|l| (l.name.clone(), l.image.clone()))
                        .collect()
                })
                .unwrap_or_default();
            if !boxes.is_empty() {
                body.push(sub(cx, "hwContainers"));
                let top = boxes
                    .iter()
                    .filter_map(|b| b["cpu"].as_f64())
                    .fold(1.0_f64, f64::max);
                body.push(
                    ui::bars(
                        cx,
                        boxes
                            .iter()
                            .take(12)
                            .map(|b| {
                                let cpu = b["cpu"].as_f64().unwrap_or(0.0);
                                let name = s(b, "name");
                                let label = match images.get(&name) {
                                    Some(image) => {
                                        let short: String = image.chars().take(26).collect();
                                        format!("{name} · {short}")
                                    }
                                    None => name,
                                };
                                (
                                    label,
                                    (cpu / top) as f32,
                                    format!(
                                        "{cpu:.1}% · {}",
                                        human(b["memory_bytes"].as_u64().unwrap_or(0))
                                    ),
                                    theme.primary,
                                )
                            })
                            .collect(),
                    )
                    .into_any_element(),
                );
            }
            if !s(&r, "note").is_empty() {
                body.push(ui::banner(cx, s(&r, "note"), false).into_any_element());
            }
        }
        ui::card(cx, Some(self.tr("hwTitle")), body).into_any_element()
    }

    fn trend_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let hours = self.trend_hours.get(&id).copied().unwrap_or(24);
        let mut body = vec![
            ui::muted(cx, self.tr("trNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "trend", &self.tr("f2bLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["trend", "trend-on", "trend-off", "trend-read"]));
        // The other half of watching a server while the window is shut: alerts, on the next tab.
        let alerts = match self.m.result(id, "alerts").map(|a| a["on"] == true) {
            Some(on) => ui::row()
                .child(ui::chip(
                    if on { theme.success } else { theme.warning },
                    format!(
                        "{}: {}",
                        self.tr("wAlerts"),
                        self.tr(if on { "auOn" } else { "auOff" })
                    ),
                ))
                .child(
                    ui::button(SharedString::from(format!("watch-alerts-{id}")))
                        .label(self.tr("wOpenAlerts"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = crate::TABS.iter().position(|t| *t == "alerts").unwrap_or(0);
                            cx.notify();
                        })),
                ),
            None => ui::row().child(self.action_button(
                cx,
                id,
                "alerts",
                &self.tr("wLoadAlerts"),
                json!({}),
                false,
            )),
        };
        body.push(alerts.into_any_element());
        if let Some(st) = self.m.result(id, "trend").cloned() {
            let on = st["on"] == true;
            let mut line = ui::row().child(ui::chip(
                if on { theme.success } else { theme.warning },
                self.tr(if on { "auOn" } else { "auOff" }),
            ));
            line = line.child(ui::muted(
                cx,
                self.trf(
                    "trSpan",
                    &[
                        ("n", st["samples"].to_string()),
                        ("h", (st["span"].as_u64().unwrap_or(0) / 3600).to_string()),
                    ],
                ),
            ));
            body.push(line.into_any_element());
            if on {
                body.push(
                    self.ask_danger(
                        format!("trend-off-{id}"),
                        self.tr("trOff"),
                        id,
                        "trend-off",
                        "TREND",
                        json!({}),
                        self.tr("trAskOff"),
                        "trend",
                        cx,
                    )
                    .into_any_element(),
                );
                let ranges = ui::row().gap_1().children([6u64, 24, 168].map(|h| {
                    ui::button(SharedString::from(format!("trh-{id}-{h}")))
                        .label(self.tr(&format!("trH{h}")))
                        .when(hours == h, |b| b.outline())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.trend_hours.insert(id, h);
                            this.act(id, "trend-read", json!({"hours": h}), window, cx);
                        }))
                }));
                body.push(ranges.into_any_element());
                if self.m.result(id, "trend-read").is_none() && !self.m.is_busy(id, "trend-read") {
                    body.push(
                        self.action_button(
                            cx,
                            id,
                            "trend-read",
                            &self.tr("trShow"),
                            json!({"hours": hours}),
                            true,
                        )
                        .into_any_element(),
                    );
                }
            } else {
                body.push(
                    self.ask_button(
                        format!("trend-on-{id}"),
                        self.tr("trOn"),
                        id,
                        "trend-on",
                        "TREND",
                        json!({}),
                        self.tr("trAskOn"),
                        "trend",
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        if let Some(r) = self.m.result(id, "trend-read").cloned() {
            let points = list(&r["points"]);
            if points.len() < 2 {
                body.push(ui::muted(cx, self.tr("trFew")).into_any_element());
            } else {
                let series = |key: &str| -> Vec<(usize, f64)> {
                    points
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (i, p[key].as_f64().unwrap_or(0.)))
                        .collect()
                };
                let colors = [
                    ("cpu", "g-t-cpu", "mCpu", theme.primary),
                    ("mem", "g-t-mem", "mMem", theme.success),
                    ("disk", "g-t-disk", "mDisk", theme.warning),
                ];
                for (key, chart_id, label, color) in colors {
                    body.push(ui::section(cx, self.tr(label)).into_any_element());
                    body.push(
                        div()
                            .w_full()
                            .h(px(120.))
                            .child(percent_chart(
                                &theme,
                                series(key),
                                chart_id,
                                color,
                                "%",
                                Some(100.),
                            ))
                            .into_any_element(),
                    );
                }
            }
        }
        // What the alerts noticed in the same hours, newest first.
        if let Some(r) = self.m.result(id, "trend-read").cloned() {
            let events = list(&r["events"]);
            if !events.is_empty() {
                body.push(ui::section(cx, self.tr("trEvents")).into_any_element());
                for e in events.iter().rev().take(12) {
                    let bad = e["text"].as_str().is_some_and(|t| t.starts_with("PROBLEM"));
                    body.push(
                        ui::row()
                            .child(ui::chip(
                                if bad { theme.danger } else { theme.success },
                                super::stamp(e["time"].as_u64().unwrap_or(0)),
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .min_w_0()
                                    .child(e["text"].as_str().unwrap_or_default().to_owned()),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        ui::card(cx, Some(self.tr("trTitle")), body).into_any_element()
    }

    pub(crate) fn monitor_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        #[cfg(feature = "shots")]
        if let Some(card) = crate::shots::map_only(self, id, cx) {
            return vec![card];
        }
        let (cpu_c, mem_c, net_c, io_c, conn_c, load_c) = (
            gpui::rgb(0x86b4e3).into(),
            gpui::rgb(0xb7a8e3).into(),
            gpui::rgb(0x84d0da).into(),
            gpui::rgb(0xe3c996).into(),
            gpui::rgb(0x98cfae).into(),
            gpui::rgb(0xe3a5c3).into(),
        );
        let theme = cx.theme().clone();
        let paused = self.monitor_paused;
        let window_points = self.monitor_window;
        let head = ui::row()
            .child(ui::chip(
                if paused {
                    cx.theme().warning
                } else {
                    cx.theme().success
                },
                if paused {
                    format!("⏸ {}", self.tr("paused"))
                } else {
                    format!(
                        "● {}",
                        self.trf("live", &[("n", self.monitor_every().to_string())])
                    )
                },
            ))
            .child(
                ui::button("monitor-pause")
                    .label(self.tr(if paused { "resume" } else { "pause" }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.monitor_paused = !this.monitor_paused;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .children(
                [(2usize, "win2"), (5, "win5"), (10, "win10")].map(|(minutes, key)| {
                    let n = minutes * 60 / self.monitor_every() as usize;
                    ui::button(SharedString::from(format!("monitor-win-{n}")))
                        .label(self.tr(key))
                        .when(window_points == n, |b| b.outline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.monitor_window = n;
                            cx.notify();
                        }))
                }),
            );
        let mut out = vec![head.into_any_element()];
        if let Some(job) = self.m.failed(id, "metrics").cloned() {
            out.push(
                ui::banner(
                    cx,
                    format!("{} {}", self.tr("monitorFailed"), s(&job, "error")),
                    true,
                )
                .into_any_element(),
            );
            out.push(
                self.action_button(cx, id, "metrics", &self.tr("retry"), json!({}), true)
                    .into_any_element(),
            );
        }
        let Some(series) = self.series.get(&id) else {
            out.push(ui::muted(cx, self.tr("collecting")).into_any_element());
            out.push(ui::muted(cx, self.tr("monitorNote")).into_any_element());
            return out;
        };
        let all = &series.points;
        if all.is_empty() {
            out.push(ui::muted(cx, self.tr("collecting")).into_any_element());
            out.push(ui::muted(cx, self.tr("monitorNote")).into_any_element());
            return out;
        }
        let skip = all.len().saturating_sub(window_points);
        let pts: Vec<crate::monitor::Point> = all.iter().skip(skip).copied().collect();
        let last = *pts.last().unwrap_or(&crate::monitor::Point::default());
        let one = |f: fn(&crate::monitor::Point) -> f64| -> Vec<(usize, f64)> {
            pts.iter().enumerate().map(|(i, p)| (i, f(p))).collect()
        };
        let two = |f: fn(&crate::monitor::Point) -> f64, g: fn(&crate::monitor::Point) -> f64| {
            pts.iter()
                .enumerate()
                .map(|(i, p)| (i, f(p), g(p)))
                .collect::<Vec<_>>()
        };
        let latest = &series.latest;
        let mem_total = latest["memory"]["total_kib"].as_u64().unwrap_or(0);
        let mem_free = latest["memory"]["available_kib"].as_u64().unwrap_or(0);
        let cpus = latest["cpus"].as_u64().unwrap_or(1).max(1);
        let load = &latest["load"];
        let mounts = list(&latest["mounts"]);

        // The four figures that matter, large and light, before the graphs.
        let busiest = mounts
            .iter()
            .map(|m| {
                let total = m["total"].as_f64().unwrap_or(0.);
                let used = m["used"].as_f64().unwrap_or(0.);
                if total > 0. { used / total } else { 0. }
            })
            .fold(0., f64::max);
        let load1 = load[0].as_f64().unwrap_or(0.);
        let (good, warn, bad) = (cx.theme().success, cx.theme().warning, cx.theme().danger);
        let tone = |v: f64| {
            if v >= 90. {
                bad
            } else if v >= 70. {
                warn
            } else {
                good
            }
        };
        out.push(
            h_flex()
                .w_full()
                .gap_3()
                .flex_wrap()
                .child(ui::gauge(
                    cx,
                    self.tr("mCpu"),
                    format!("{:.0}%", last.cpu),
                    format!("{cpus} CPU"),
                    (last.cpu / 100.) as f32,
                    tone(last.cpu),
                ))
                .child(ui::gauge(
                    cx,
                    self.tr("mMem"),
                    format!("{:.0}%", last.mem),
                    format!(
                        "{} / {}",
                        gib(mem_total.saturating_sub(mem_free)),
                        gib(mem_total)
                    ),
                    (last.mem / 100.) as f32,
                    tone(last.mem),
                ))
                .child(ui::gauge(
                    cx,
                    self.tr("mDisk"),
                    format!("{:.0}%", busiest * 100.),
                    crate::monitor::rate(last.read) + " / " + &crate::monitor::rate(last.write),
                    busiest as f32,
                    tone(busiest * 100.),
                ))
                .child(ui::gauge(
                    cx,
                    "Load",
                    format!("{load1:.2}"),
                    format!("{cpus} CPU"),
                    (load1 / cpus as f64) as f32,
                    tone(load1 / cpus as f64 * 100.),
                ))
                .into_any_element(),
        );

        let cards = [
            self.graph_card(
                cx,
                "cpu",
                cpu_c,
                format!("{} · {cpus}", self.tr("mCpu")),
                format!("{:.0}%", last.cpu),
                vec![],
                percent_chart(&theme, one(|p| p.cpu), "g-cpu", cpu_c, "%", Some(100.)),
            ),
            self.graph_card(
                cx,
                "memory-stick",
                mem_c,
                self.tr("mMem"),
                format!(
                    "{:.0}% · {} / {}",
                    last.mem,
                    gib(mem_total.saturating_sub(mem_free)),
                    gib(mem_total)
                ),
                vec![],
                percent_chart(&theme, one(|p| p.mem), "g-mem", mem_c, "%", Some(100.)),
            ),
            self.graph_card(
                cx,
                "network",
                net_c,
                self.tr("mNet"),
                format!(
                    "↓ {}  ↑ {}",
                    crate::monitor::rate(last.rx),
                    crate::monitor::rate(last.tx)
                ),
                vec![(net_c, self.tr("received")), (io_c, self.tr("sent"))],
                duo_chart(
                    &theme,
                    two(|p| p.rx, |p| p.tx),
                    "g-net",
                    (net_c, io_c),
                    (self.tr("received"), self.tr("sent")),
                ),
            ),
            self.graph_card(
                cx,
                "hard-drive",
                io_c,
                self.tr("mDisk"),
                format!(
                    "R {}  W {}",
                    crate::monitor::rate(last.read),
                    crate::monitor::rate(last.write)
                ),
                vec![(io_c, self.tr("readLbl")), (cpu_c, self.tr("writeLbl"))],
                duo_chart(
                    &theme,
                    two(|p| p.read, |p| p.write),
                    "g-disk",
                    (io_c, cpu_c),
                    (self.tr("readLbl"), self.tr("writeLbl")),
                ),
            ),
            self.graph_card(
                cx,
                "gauge",
                load_c,
                format!("{} · {}", self.tr("mLoad"), self.tr("load1")),
                format!(
                    "{:.2}  ·  {:.2}  ·  {:.2}",
                    load[0].as_f64().unwrap_or(0.0),
                    load[1].as_f64().unwrap_or(0.0),
                    load[2].as_f64().unwrap_or(0.0)
                ),
                vec![],
                percent_chart(&theme, one(|p| p.load), "g-load", load_c, "", None),
            ),
            self.graph_card(
                cx,
                "activity",
                conn_c,
                self.tr("mConns"),
                format!("{}", last.conns as u64),
                vec![],
                percent_chart(&theme, one(|p| p.conns), "g-conns", conn_c, "", None),
            ),
        ];
        out.push(
            h_flex()
                .w_full()
                .gap_3()
                .flex_wrap()
                .items_stretch()
                .children(cards)
                .into_any_element(),
        );
        if !mounts.is_empty() {
            let rows: Vec<AnyElement> = mounts
                .iter()
                .map(|m| {
                    let total = m["total"].as_u64().unwrap_or(1).max(1);
                    let used = m["used"].as_u64().unwrap_or(0);
                    let share = used as f32 / total as f32;
                    let color = if share > 0.9 {
                        cx.theme().danger
                    } else if share > 0.75 {
                        cx.theme().warning
                    } else {
                        cx.theme().success
                    };
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .w(px(160.))
                                .flex_none()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(s(m, "mount")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(8.))
                                .rounded_full()
                                .bg(cx.theme().border)
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(gpui::relative(share.clamp(0., 1.)))
                                        .bg(color),
                                ),
                        )
                        .child(
                            div()
                                .w(px(190.))
                                .flex_none()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{} / {} · {:.0}%",
                                    gib(used / 1024),
                                    gib(total / 1024),
                                    share * 100.
                                )),
                        )
                        .into_any_element()
                })
                .collect();
            out.push(ui::card(cx, Some(self.tr("mSpace")), rows).into_any_element());
        }
        if let Some(card) = self.net_map_card(id, cx) {
            out.push(card);
        }
        out.push(ui::muted(cx, self.tr("monitorNote")).into_any_element());
        out.push(self.trend_card(id, cx));
        out.push(self.hardware_card(id, cx));
        out
    }

    pub(crate) fn log_inputs(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<InputState>) {
        if let Some(pair) = self.log_inputs.get(&id) {
            return pair.clone();
        }
        let hint_unit = self.tr("logUnit");
        let hint_find = self.tr("logFind");
        let unit = cx.new(|cx| InputState::new(window, cx).placeholder(hint_unit));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(hint_find));
        // Typing in the search box filters what is already on the screen.
        cx.subscribe_in(
            &find,
            window,
            |_, _, event: &gpui_component::input::InputEvent, _, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();
        self.log_inputs.insert(id, (unit.clone(), find.clone()));
        (unit, find)
    }

    pub(crate) fn logs_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (unit, find) = self.log_inputs(id, window, cx);
        let result = self.m.result(id, "logs").cloned();
        let level = result
            .as_ref()
            .map_or("err".to_owned(), |r| s(r, "priority"));
        let period = result.as_ref().map_or("1d".to_owned(), |r| s(r, "since"));
        let busy = self.m.is_busy(id, "logs");
        let run = {
            let unit = unit.clone();
            move |this: &mut Twc,
                  level: &str,
                  period: &str,
                  window: &mut Window,
                  cx: &mut Context<Twc>| {
                let unit = unit.read(cx).value().trim().to_owned();
                this.act(
                    id,
                    "logs",
                    json!({"priority": level, "since": period, "lines": 500, "unit": unit}),
                    window,
                    cx,
                );
            }
        };
        let chips = |items: [(&'static str, &'static str); 3],
                     current: &str,
                     is_level: bool,
                     this: &Self,
                     cx: &mut Context<Self>| {
            let run = run.clone();
            let (level, period) = (level.clone(), period.clone());
            ui::row().gap_1().children(items.map(|(value, key)| {
                let run = run.clone();
                let (level, period) = (level.clone(), period.clone());
                ui::button(SharedString::from(format!("log-{is_level}-{value}")))
                    .label(this.tr(key))
                    .when(current == value, |b| b.outline())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if is_level {
                            run(this, value, &period, window, cx)
                        } else {
                            run(this, &level, value, window, cx)
                        }
                    }))
            }))
        };
        let periods = [("1h", "p1h"), ("1d", "p1d"), ("7d", "p7d")];
        let levels = [("err", "lvErr"), ("warning", "lvWarn"), ("info", "lvAll")];
        let level_chips = chips(levels, &level, true, self, cx);
        let period_chips = chips(periods, &period, false, self, cx);
        let controls = ui::card(
            cx,
            None,
            vec![
                ui::row()
                    .child(level_chips)
                    .child(div().w(px(12.)))
                    .child(period_chips)
                    .into_any_element(),
                ui::row()
                    .items_end()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .child(Input::new(&unit).small()),
                    )
                    .child(
                        ui::button(SharedString::from(format!("log-show-{id}")))
                            .outline()
                            .loading(busy)
                            .disabled(busy)
                            .label(self.tr("showLogs"))
                            .on_click({
                                let (level, period) = (level.clone(), period.clone());
                                let run = run.clone();
                                cx.listener(move |this, _, window, cx| {
                                    run(this, &level, &period, window, cx)
                                })
                            }),
                    )
                    .into_any_element(),
                div().child(Input::new(&find).small()).into_any_element(),
            ],
        );
        let mut out = vec![controls.into_any_element()];
        out.extend(self.status_for(cx, id, &["logs"]));
        let Some(result) = result else {
            return out;
        };
        let needle = find.read(cx).value().trim().to_lowercase();
        use tw_client::loglevel::{Level, level as mark};
        let found: Vec<String> = strings(&result["lines"])
            .into_iter()
            .filter(|l| needle.is_empty() || l.to_lowercase().contains(&needle))
            .collect();
        let bad = found.iter().filter(|l| mark(l) == Level::Bad).count();
        let warn = found.iter().filter(|l| mark(l) == Level::Warn).count();
        let only = self.log_marked.contains(&id);
        let lines: Vec<String> = found
            .into_iter()
            .filter(|l| !only || mark(l) != Level::Plain)
            .take(500)
            .collect();
        let summary = ui::row()
            .child(ui::muted(
                cx,
                self.trf("logShown", &[("n", lines.len().to_string())]),
            ))
            .child(ui::badge(
                "serious",
                self.trf("logBad", &[("n", bad.to_string())]),
            ))
            .child(ui::badge(
                "warn",
                self.trf("logWarn", &[("n", warn.to_string())]),
            ))
            .child(
                ui::button(SharedString::from(format!("log-follow-{id}")))
                    .label(self.tr("logFollow"))
                    .when(self.log_follow.contains(&id), |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.log_follow.remove(&id) {
                            this.log_follow.insert(id);
                        }
                        cx.notify();
                    })),
            )
            .child(
                ui::button(SharedString::from(format!("log-marked-{id}")))
                    .label(self.tr("logOnly"))
                    .when(only, |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.log_marked.remove(&id) {
                            this.log_marked.insert(id);
                        }
                        cx.notify();
                    })),
            );
        let mut body = vec![summary.into_any_element()];
        body.push(if lines.is_empty() {
            ui::callout(cx, cx.theme().success, self.tr("logEmpty")).into_any_element()
        } else {
            ui::log(cx, &lines.join("\n")).into_any_element()
        });
        out.push(ui::card(cx, None, body).into_any_element());
        out.push(ui::muted(cx, self.tr("logNewest")).into_any_element());
        out
    }
}
