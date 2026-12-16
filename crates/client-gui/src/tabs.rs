//! What each tab of a server shows and does. A port of the first (web) interface, tab by tab.
use crate::dialogs::Command;
use crate::{
    Cont, TABS, Twc,
    dialogs::{Block, Done},
    outcome, ui,
};
use gpui::{
    Animation, AnimationExt as _, InteractiveElement as _, StatefulInteractiveElement as _,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, SharedString,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState},
    notification::NotificationType,
    scroll::ScrollableElement,
    spinner::Spinner,
    v_flex,
};
use serde_json::{Value, json};
use std::time::Duration;
use std::{collections::BTreeSet, sync::Arc};
use tw_client::i18n::{error_text, t};

const PROFILES: [&str; 6] = [
    "common",
    "web",
    "database",
    "blockchain",
    "low-latency",
    "files",
];

/// Height of a row of a long list: the rows must be equal for a virtual list.
const ROW: f32 = 28.;

fn s(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

fn num(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}

fn list(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn strings(v: &Value) -> Vec<String> {
    list(v)
        .iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

fn gib(kib: u64) -> String {
    if kib == 0 {
        "?".into()
    } else {
        format!("{:.1} GiB", kib as f64 / 1_048_576.0)
    }
}

/// `2026-12-15 09:50 UTC` from seconds since 1970.
/// Interfaces a person knows (not the dozens of veth and bridge ones that containers make),
/// and how many were left out.
fn real_interfaces(all: &[String]) -> (Vec<String>, usize) {
    let virtual_name = |n: &str| {
        [
            "veth", "br-", "docker", "virbr", "cali", "flannel", "cni", "lo",
        ]
        .iter()
        .any(|p| n == *p || n.starts_with(p) && *p != "lo")
    };
    let real: Vec<String> = all.iter().filter(|n| !virtual_name(n)).cloned().collect();
    let hidden = all.len() - real.len();
    (real, hidden)
}

pub fn stamp(seconds: u64) -> String {
    if seconds == 0 {
        return "—".into();
    }
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days since 1970 to a calendar date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// `sda (214748364800 bytes)` as `sda 200 GiB`, without loop, RAM and optical devices.
fn real_disks(disks: &[String]) -> String {
    disks
        .iter()
        .filter(|d| {
            !["loop", "ram", "zram", "sr"]
                .iter()
                .any(|p| d.starts_with(p))
        })
        .map(|d| match (d.find('('), d.find(" bytes)")) {
            (Some(a), Some(b)) if a < b => match d[a + 1..b].parse::<f64>() {
                Ok(bytes) => format!("{}{:.0} GiB", &d[..a], bytes / 1_073_741_824.0),
                Err(_) => d.clone(),
            },
            _ => d.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The icon and the colour of a tab, in the column and in its head.
pub fn tab_look(tab: &str) -> (&'static str, u32) {
    match tab {
        "overview" => ("layout-dashboard", 0x60a5fa),
        "diagnose" => ("stethoscope", 0x34d399),
        "updates" => ("download", 0xfbbf24),
        "programs" => ("package", 0xa78bfa),
        "security" => ("shield-check", 0xf87171),
        "tune" => ("sliders-horizontal", 0x22d3ee),
        "services" => ("server", 0xfb923c),
        "containers" => ("container", 0x38bdf8),
        "monitor" => ("chart-no-axes-combined", 0x4ade80),
        "logs" => ("scroll-text", 0xf472b6),
        "access" => ("key-round", 0xfb7185),
        "disk" => ("hard-drive", 0x2dd4bf),
        "backup" => ("archive", 0xfdba74),
        "files" => ("folder-open", 0xfcd34d),
        "terminal" => ("square-terminal", 0x86efac),
        "alerts" => ("bell-ring", 0xfca5a5),
        "kernel" => ("cpu", 0xa3e635),
        "history" => ("clock", 0x94a3b8),
        _ => ("file-text", 0xc4b5fd),
    }
}

/// What the overview found that a person may act on.
struct Todo {
    /// (problems, warnings) of the audit, once it has run.
    problems: Option<(usize, usize)>,
    updates: Option<u64>,
    security: u64,
    reboot: bool,
    services: Option<u64>,
    /// Failed services and containers that are not well.
    failed: Vec<String>,
}

impl Twc {
    pub fn tab_content(
        &mut self,
        server: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = server["id"].as_u64().unwrap_or_default();
        let tab = TABS[self.tab];
        let mut body = match tab {
            "overview" => self.overview_tab(id, server, cx),
            "diagnose" => self.diagnose_tab(id, window, cx),
            "updates" => self.updates_tab(id, cx),
            "programs" => self.programs_tab(id, cx),
            "security" => self.security_tab(id, server, cx),
            "access" => self.access_tab(id, window, cx),
            "disk" => self.disk_tab(id, cx),
            "backup" => self.backup_tab(id, cx),
            "files" => self.files_tab(id, window, cx),
            "terminal" => self.terminal_tab(id, window, cx),
            "alerts" => self.alerts_tab(id, window, cx),
            "kernel" => self.kernel_tab(id, cx),
            "tune" => self.tune_tab(id, cx),
            "services" => self.services_tab(id, cx),
            "containers" => self.containers_tab(id, window, cx),
            "monitor" => self.monitor_tab(id, cx),
            "logs" => self.logs_tab(id, window, cx),
            "history" => self.history_tab(id, cx),
            _ => self.report_tab(id, server, cx),
        };
        if tab != "terminal" {
            body.insert(0, self.page_header(tab, cx));
        }
        body
    }

    /// The same head on every tab: an icon on its colour, the name, and one line of what it is for.
    fn page_header(&self, tab: &str, cx: &mut Context<Self>) -> AnyElement {
        let (icon, color) = tab_look(tab);
        h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .pb_1()
            .child(ui::icon_tile(icon, gpui::rgb(color).into(), 40.))
            .child(
                // Takes what is left of the width and no more: long lines wrap.
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(self.tr(&format!("t_{tab}"))),
                    )
                    .child(ui::muted(cx, self.tr(&format!("td_{tab}"))))
                    // What the tab is for, in words for someone who does not run servers.
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().foreground.opacity(0.8))
                            .child(self.tr(&format!("th_{tab}"))),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ helpers

    pub fn action_button(
        &self,
        cx: &mut Context<Self>,
        id: u64,
        action: &'static str,
        label: &str,
        params: Value,
        primary: bool,
    ) -> Button {
        let busy = self.m.is_busy(id, action);
        let b = ui::button(SharedString::from(format!("{id}-{action}-{label}")))
            .label(label.to_owned())
            .loading(busy)
            .disabled(busy)
            .when(primary, |b| b.primary());
        b.on_click(
            cx.listener(move |this, _, window, cx| {
                this.act(id, action, params.clone(), window, cx)
            }),
        )
    }

    /// The outcome of an apt run: the figures, what to look at, and the full log folded away.
    pub fn result_card(
        &self,
        cx: &mut Context<Self>,
        key: &str,
        title: String,
        text: &str,
        hint: Option<String>,
    ) -> AnyElement {
        use tw_client::digest::{Kind, digest};
        let d = digest(text);
        let theme = cx.theme().clone();
        let mut chips = ui::row();
        for (n, label, color) in [
            (d.upgraded, "dg_upgraded", theme.success),
            (d.installed, "dg_installed", theme.success),
            (d.removed, "dg_removed", theme.warning),
            (d.configured, "dg_configured", theme.muted_foreground),
            (d.errors, "dg_errors", theme.danger),
            (d.warnings, "dg_warnings", theme.warning),
        ] {
            if n > 0 {
                chips = chips.child(ui::chip(color, format!("{} {n}", self.tr(label))));
            }
        }
        let mut body: Vec<AnyElement> = vec![chips.into_any_element()];
        let points: Vec<AnyElement> = d
            .key
            .iter()
            .filter(|(kind, _)| *kind != Kind::Good)
            .map(|(kind, line)| {
                let color = match kind {
                    Kind::Error => theme.danger,
                    Kind::Warn => theme.warning,
                    _ => theme.primary,
                };
                ui::callout(cx, color, line.clone()).into_any_element()
            })
            .collect();
        if !points.is_empty() {
            body.push(ui::label(cx, self.tr("keyPoints")).into_any_element());
            body.extend(points);
        }
        if let Some(hint) = hint {
            body.push(ui::muted(cx, hint).into_any_element());
        }
        let lines = text.lines().count();
        let open = self.open.contains(key);
        let toggle_key = key.to_owned();
        body.push(
            ui::button(SharedString::from(format!("log-{key}")))
                .xsmall()
                .ghost()
                .label(if open {
                    self.tr("hideLog")
                } else {
                    self.trf("showLog", &[("n", lines.to_string())])
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open.remove(&toggle_key) {
                        this.open.insert(toggle_key.clone());
                    }
                    cx.notify();
                }))
                .into_any_element(),
        );
        if open {
            body.push(ui::pre(cx, text.to_owned()).into_any_element());
        }
        ui::card(cx, Some(title), body).into_any_element()
    }

    /// The error of the last run of an action, with a way to trust a new host key.
    pub(crate) fn failure(
        &self,
        cx: &mut Context<Self>,
        id: u64,
        action: &str,
    ) -> Option<AnyElement> {
        let job = self.m.failed(id, action)?;
        let mut text = s(job, "error");
        if job["kind"] == "hostkey-changed" {
            text = format!("{}\n{}", self.tr("hostChanged"), text);
        }
        // An error may carry the end of a log below its first line: show that as a log.
        Some(match text.split_once('\n') {
            Some((head, rest)) if !rest.trim().is_empty() => v_flex()
                .w_full()
                .gap_2()
                .child(ui::banner(cx, head.to_owned(), true))
                .child(ui::pre(cx, rest.trim().to_owned()))
                .into_any_element(),
            _ => ui::banner(cx, text, true).into_any_element(),
        })
    }

    /// What a waiting or running job is doing, for how long, and a way out while it waits.
    fn progress(&self, cx: &mut Context<Self>, id: u64, action: &str) -> Option<AnyElement> {
        let job = self.m.job(id, action)?;
        let state = job["state"].as_str().unwrap_or_default();
        if !matches!(state, "queued" | "running") {
            return None;
        }
        let running = state == "running";
        let step = s(job, "step");
        let label = if running && !step.is_empty() {
            self.tr(&format!("step_{step}"))
        } else {
            self.tr(state)
        };
        let since = job[if running { "began" } else { "started" }]
            .as_u64()
            .unwrap_or(0);
        let elapsed = if since > 0 {
            self.trf(
                "sec",
                &[("n", self.m.now().saturating_sub(since).to_string())],
            )
        } else {
            String::new()
        };
        let job_id = job["id"].as_u64();
        let mut row = ui::row()
            .child(Spinner::new().small())
            .child(ui::muted(cx, label))
            .child(ui::muted(cx, elapsed));
        if state == "queued"
            && let Some(job_id) = job_id
        {
            row = row.child(
                ui::button(SharedString::from(format!("cancel-{job_id}")))
                    .xsmall()
                    .label(self.tr("cancelJob"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Err(e) = this.m.app.cancel(job_id) {
                            this.error(e, window, cx);
                        }
                    })),
            );
        }
        let mut col = v_flex().gap_2().child(row);
        let wait = format!("wait_{action}");
        let explained = self.tr(&wait);
        if explained != wait {
            col = col.child(ui::muted(cx, explained).text_xs());
        }
        if let Some(share) = job["progress"]["share"].as_f64() {
            col = col
                .child(ui::meter(cx, share as f32, cx.theme().primary))
                .child(ui::muted(
                    cx,
                    format!("{:.0}% · {}", share * 100.0, s(&job["progress"], "text")),
                ));
        }
        let tail = s(job, "tail");
        if !tail.is_empty() {
            col = col.child(ui::pre(cx, tail));
        }
        Some(ui::card(cx, None, vec![col.into_any_element()]).into_any_element())
    }

    pub(crate) fn status_for(
        &self,
        cx: &mut Context<Self>,
        id: u64,
        actions: &[&str],
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for a in actions {
            out.extend(self.failure(cx, id, a));
        }
        for a in actions {
            out.extend(self.progress(cx, id, a));
        }
        out
    }

    fn checkbox(
        &self,
        key: String,
        on: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Twc, bool) + 'static,
    ) -> Checkbox {
        Checkbox::new(SharedString::from(key))
            .checked(on)
            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                change(this, *v);
                cx.notify();
            }))
    }

    /// The templates as small buttons, where a card would take too much room.
    fn profile_picker(&self, cx: &mut Context<Self>, id: u64, locked: bool) -> AnyElement {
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
                    .xsmall()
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

    /// The templates as cards: what the server is for, what Tunewright will and will not do.
    fn profile_cards(&self, cx: &mut Context<Self>, id: u64, locked: bool) -> AnyElement {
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
                .rounded_xl()
                .border_1()
                .border_color(border)
                .bg(cx.theme().sidebar)
                .child(div().absolute().inset_0().rounded_xl().bg(wash))
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(ui::icon_tile(icon, color, 40.))
                        .child(
                            div()
                                .flex_1()
                                .font_semibold()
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

    // ------------------------------------------------------------ overview

    fn overview_tab(&mut self, id: u64, server: &Value, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
            .rounded_xl()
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
                                    .font_bold()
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
                            .font_semibold()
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
                        .xsmall()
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
                    .xsmall()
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
            (self.tr("firewall"), s(scan, "firewall")),
        ];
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
            ui::label(cx, self.tr("network")).into_any_element(),
            network.into_any_element(),
            ui::label(cx, self.tr("ports")).into_any_element(),
            port_chips.into_any_element(),
        ];
        system.insert(
            4,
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
                    .xsmall()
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

    /// What waits for the person, most pressing first, each with the way there.
    fn todo_card(&mut self, id: u64, todo: Todo, cx: &mut Context<Self>) -> AnyElement {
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
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(what),
                            )
                            .child(ui::muted(cx, why)),
                    )
                    // The reboot is the person's own act: there is nowhere to send them.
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
    fn score_history(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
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

    // ------------------------------------------------------------ diagnosis

    fn diag_inputs(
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

    fn diagnose_system_tab(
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
                            .child(Input::new(&seconds)),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .flex_1()
                            .child(ui::muted(cx, self.tr("peer")))
                            .child(Input::new(&peer)),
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

    // ------------------------------------------------------------ updates

    /// Preview first, then ask for the word, then upgrade.
    pub fn upgrade(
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

    fn updates_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                    .xsmall()
                    .label(self.tr("selectSecurity"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.m.form(id).chosen = sec.iter().cloned().collect();
                        cx.notify();
                    }))
            })
            .child(
                ui::button(SharedString::from(format!("clear-{id}")))
                    .xsmall()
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
    fn cve_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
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

    /// The baseline check: what fails is listed, what passes is only counted.
    fn compliance_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("cisNote")).into_any_element(),
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "compliance",
                    &self.tr("cisRun"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["compliance", "cis-fix", "cis-undo"]));
        if let Some(r) = self.m.result(id, "compliance").cloned() {
            let n = |key: &str| r[key].as_u64().unwrap_or(0).to_string();
            body.push(
                ui::row()
                    .child(ui::chip(
                        cx.theme().success,
                        self.trf("cisPassed", &[("n", n("passed"))]),
                    ))
                    .child(ui::chip(
                        cx.theme().danger,
                        self.trf("cisFailed", &[("n", n("failed"))]),
                    ))
                    .child(ui::chip(
                        cx.theme().muted_foreground,
                        self.trf("cisUnknown", &[("n", n("unknown"))]),
                    ))
                    .into_any_element(),
            );
            for c in list(&r["checks"]).iter().filter(|c| c["status"] != "pass") {
                let failed = c["status"] == "fail";
                let detail = format!(
                    "{}: {} · {}: {}",
                    self.tr("cisWant"),
                    s(c, "want"),
                    self.tr("cisFound"),
                    s(c, "found")
                );
                body.push(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            ui::row()
                                .child(ui::badge(
                                    if failed { "serious" } else { "info" },
                                    s(c, "area"),
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().foreground)
                                        .child(s(c, "title")),
                                ),
                        )
                        .child(ui::muted(cx, detail))
                        .children(self.cis_button(id, c, cx))
                        .into_any_element(),
                );
            }
            // What was fixed can be put back.
            for c in list(&r["checks"])
                .iter()
                .filter(|c| c["status"] == "pass" && c["applied"] == true)
            {
                body.push(
                    ui::row()
                        .child(ui::badge("good", self.tr("cisFixed")))
                        .child(div().text_sm().child(s(c, "title")))
                        .children(self.cis_button(id, c, cx))
                        .into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("cisTitle")), body).into_any_element()
    }

    // ------------------------------------------------------------ programs

    /// Preview on every server, show what each would get, ask for the word, install.
    pub fn install_programs(
        &mut self,
        ids: Vec<u64>,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() || names.is_empty() {
            return;
        }
        let text = self.tr("preparing");
        self.toast(NotificationType::Info, text, window, cx);
        let then: Cont = {
            let names = names.clone();
            Box::new(move |twc, jobs, window, cx| {
                let ready: Vec<(u64, Value)> = jobs
                    .iter()
                    .filter(|j| j["state"] == "done")
                    .filter_map(|j| Some((j["server"].as_u64()?, j["result"].clone())))
                    .collect();
                let work: Vec<(u64, Value)> = ready
                    .iter()
                    .filter(|r| !list(&r.1["plan"]).is_empty())
                    .cloned()
                    .collect();
                if work.is_empty() {
                    if !ready.is_empty() {
                        let text = twc.tr("nothingToInstall");
                        twc.toast(NotificationType::Info, text, window, cx);
                    }
                    return;
                }
                let mut blocks = Vec::new();
                for (server, r) in &ready {
                    let plan = list(&r["plan"]);
                    let wanted = strings(&r["names"]);
                    let mut heading = twc.m.name(*server);
                    if !plan.is_empty() {
                        heading = format!(
                            "{heading} — {}",
                            twc.trf("toInstall", &[("n", plan.len().to_string())])
                        );
                    }
                    blocks.push(Block::Heading(heading));
                    if !plan.is_empty() {
                        let lines: Vec<String> = plan
                            .iter()
                            .map(|x| {
                                let tail = if !s(x, "old").is_empty() {
                                    format!("{} → {}", s(x, "old"), s(x, "new"))
                                } else if wanted.contains(&s(x, "name")) {
                                    s(x, "new")
                                } else {
                                    format!("{} ({})", s(x, "new"), twc.tr("newDep"))
                                };
                                format!("{}  {tail}", s(x, "name"))
                            })
                            .collect();
                        blocks.push(Block::Pre(lines.join("\n")));
                    }
                    for v in list(&r["repositories"]) {
                        blocks.push(Block::Banner(format!(
                            "{} {}",
                            twc.trf("connectsRepo", &[("name", s(&v, "name"))]),
                            s(&v, "url")
                        )));
                    }
                    for name in strings(&r["snaps"]) {
                        blocks.push(Block::Banner(twc.trf("snapNote", &[("name", name)])));
                    }
                    let installed = strings(&r["installed"]);
                    if !installed.is_empty() {
                        blocks.push(Block::Muted(
                            twc.trf("alreadyThere", &[("list", installed.join(", "))]),
                        ));
                    }
                    let unavailable = strings(&r["unavailable"]);
                    if !unavailable.is_empty() {
                        blocks.push(Block::Muted(
                            twc.trf("notOffered", &[("list", unavailable.join(", "))]),
                        ));
                    }
                }
                blocks.push(Block::Muted(twc.tr("programsNote")));
                let server_ids: Vec<u64> = work.iter().map(|w| w.0).collect();
                let done: Done = {
                    let names = names.clone();
                    Box::new(move |twc, words, window, cx| {
                        twc.bulk = Some(("install".into(), work.iter().map(|w| w.0).collect()));
                        let mut started = Vec::new();
                        for (server, r) in &work {
                            let pins: Vec<Value> = list(&r["repositories"])
                                .iter()
                                .map(|v| v["pin"].clone())
                                .collect();
                            let params = json!({"names": r["names"], "plan": r["plan"], "repositories": pins});
                            if let Ok(j) = twc.m.start("install", &[*server], params, &words) {
                                started.extend(j);
                            }
                        }
                        let (work, names) = (work.clone(), names.clone());
                        twc.batches_push(
                            started,
                            Box::new(move |twc, done, window, cx| {
                                let stale: Vec<u64> = done
                                    .iter()
                                    .filter(|j| j["kind"] == "stale-plan")
                                    .filter_map(|j| j["server"].as_u64())
                                    .collect();
                                for (server, r) in &work {
                                    if done
                                        .iter()
                                        .any(|j| j["server"] == *server && j["state"] == "done")
                                    {
                                        for n in strings(&r["names"]) {
                                            twc.m.form(*server).programs.remove(&n);
                                            twc.bulk_programs.remove(&n);
                                        }
                                    }
                                    twc.act(*server, "programs", json!({}), window, cx);
                                    twc.act(*server, "overview", json!({}), window, cx);
                                }
                                if !stale.is_empty() {
                                    let text = twc.tr("planChanged");
                                    twc.toast(NotificationType::Warning, text, window, cx);
                                    twc.install_programs(stale, names, window, cx);
                                }
                            }),
                        );
                        let _ = window;
                        cx.notify();
                    })
                };
                twc.consent(&["INSTALL"], blocks, &server_ids, false, done, window, cx);
            })
        };
        let mut started = Vec::new();
        for id in &ids {
            match self
                .m
                .start("preview-programs", &[*id], json!({"names": names}), &[])
            {
                Ok(j) => started.extend(j),
                Err(e) => {
                    let text = error_text(self.lang(), &e);
                    self.error(text, window, cx);
                }
            }
        }
        self.batches_push(started, then);
    }

    /// Uninstalling: first work out what would go with the program, show it, and only after
    /// the typed word remove it. The catalogue is read again afterwards.
    pub fn remove_programs(
        &mut self,
        id: u64,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.tr("preparingRemove");
        self.toast(NotificationType::Info, text, window, cx);
        let then: Cont = Box::new(move |twc, jobs, window, cx| {
            let Some(r) = jobs
                .iter()
                .find(|j| j["state"] == "done")
                .map(|j| j["result"].clone())
            else {
                return;
            };
            let plan = list(&r["plan"]);
            if plan.is_empty() {
                let text = twc.tr("nothingToRemove");
                twc.toast(NotificationType::Info, text, window, cx);
                return;
            }
            let lines: Vec<String> = plan
                .iter()
                .map(|x| format!("{}  {}", s(x, "name"), s(x, "old")))
                .collect();
            let blocks = vec![
                Block::Heading(format!(
                    "{} — {}",
                    twc.m.name(id),
                    twc.trf("willRemove", &[("n", plan.len().to_string())])
                )),
                Block::Pre(lines.join("\n")),
                Block::Banner(twc.tr("removeNote")),
            ];
            let done: Done = Box::new(move |twc, words, window, cx| {
                let params = json!({"names": r["names"], "plan": r["plan"]});
                let after: Cont = Box::new(move |twc, _, window, cx| {
                    twc.act(id, "programs", json!({}), window, cx);
                    twc.act(id, "overview", json!({}), window, cx);
                });
                twc.run("remove", &[id], params, &words, window, cx, Some(after));
            });
            twc.consent(&["REMOVE"], blocks, &[id], true, done, window, cx);
        });
        self.run(
            "preview-remove",
            &[id],
            json!({"names": names}),
            &[],
            window,
            cx,
            Some(then),
        );
    }

    /// The catalogue with tick boxes, grouped as `tw` sends it.
    fn catalogue_list(
        &self,
        cx: &mut Context<Self>,
        prefix: &str,
        entries: &[Value],
        chosen: &BTreeSet<String>,
        bulk: bool,
        id: u64,
    ) -> Vec<AnyElement> {
        let mut categories: Vec<String> = Vec::new();
        for e in entries {
            let c = s(e, "category");
            if !categories.contains(&c) {
                categories.push(c);
            }
        }
        categories
            .into_iter()
            .enumerate()
            .map(|(index, category)| {
                let inside: Vec<&Value> = entries
                    .iter()
                    .filter(|e| s(e, "category") == category)
                    .collect();
                let missing: Vec<String> = inside
                    .iter()
                    .filter(|e| e["installed"] != true)
                    .map(|e| s(e, "name"))
                    .collect();
                let title = {
                    let key = format!("c_{category}");
                    let text = self.tr(&key);
                    if text == key { category.clone() } else { text }
                };
                let none_missing = missing.is_empty();
                let tick = ui::button(SharedString::from(format!("{prefix}tickcat-{category}")))
                    .xsmall()
                    .label(self.tr("tickCategory"))
                    .disabled(none_missing)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let set = if bulk {
                            &mut this.bulk_programs
                        } else {
                            &mut this.m.form(id).programs
                        };
                        set.extend(missing.iter().cloned());
                        cx.notify();
                    }));
                let rows: Vec<AnyElement> = inside
                    .iter()
                    .map(|e| {
                        let name = s(e, "name");
                        let installed = e["installed"] == true;
                        let n = name.clone();
                        let lead: AnyElement = if installed {
                            div()
                                .w(px(20.))
                                .text_color(cx.theme().success)
                                .child("✓")
                                .into_any_element()
                        } else {
                            self.checkbox(
                                format!("{prefix}{name}"),
                                chosen.contains(&name),
                                cx,
                                move |this, on| {
                                    let set = if bulk {
                                        &mut this.bulk_programs
                                    } else {
                                        &mut this.m.form(id).programs
                                    };
                                    if on {
                                        set.insert(n.clone());
                                    } else {
                                        set.remove(&n);
                                    }
                                },
                            )
                            .into_any_element()
                        };
                        let how = e["method"]["kind"].as_str().unwrap_or("none");
                        let managed =
                            e["managed"] != false || matches!(how, "apt" | "snap" | "files");
                        let how_text = match how {
                            "apt" => format!("apt: {}", s(&e["method"], "what")),
                            "snap" => format!("snap: {}", s(&e["method"], "what")),
                            "files" => format!(
                                "{}: {}",
                                self.tr("byHand"),
                                list(&e["method"]["what"])
                                    .first()
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                            ),
                            "other" => s(&e["method"], "what"),
                            _ => self.tr("otherWay"),
                        };
                        let remove = (installed && managed && !bulk).then(|| {
                            let n = name.clone();
                            ui::button(SharedString::from(format!("rm-{prefix}{name}")))
                                .xsmall()
                                .ghost()
                                .danger()
                                .label(self.tr("uninstall"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_programs(id, vec![n.clone()], window, cx)
                                }))
                        });
                        // One program at once: the same list as the bar below, with one name.
                        let install_one = (!installed && !bulk).then(|| {
                            let n = name.clone();
                            ui::button(SharedString::from(format!("in-{prefix}{name}")))
                                .xsmall()
                                .primary()
                                .label(self.tr("install"))
                                .disabled(
                                    self.m.is_busy(id, "install")
                                        || self.m.is_busy(id, "preview-programs"),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.install_programs(vec![id], vec![n.clone()], window, cx)
                                }))
                        });
                        h_flex()
                            .gap_3()
                            .py_1()
                            .items_center()
                            .child(lead)
                            .child(
                                div()
                                    .w(px(140.))
                                    .flex_none()
                                    .font_semibold()
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(s(e, "about")),
                            )
                            .when(!s(e, "note").is_empty(), |d| {
                                d.child(ui::badge("", s(e, "note")))
                            })
                            .when(!s(e, "source").is_empty() && !installed, |d| {
                                d.child(ui::badge(
                                    "warn",
                                    self.trf("fromMaker", &[("name", s(e, "source"))]),
                                ))
                            })
                            .when(installed && e["managed"] == false, |d| {
                                d.child(ui::badge("", how_text.clone()))
                            })
                            .children(install_one)
                            .children(remove)
                            .into_any_element()
                    })
                    .collect();
                // The first group is open, the others closed; a click turns it round.
                let fold_key = format!("cat-{prefix}{id}-{category}");
                let unfolded = self.open.contains(&fold_key) != (index == 0);
                let have = inside.iter().filter(|e| e["installed"] == true).count();
                let head = ui::row()
                    .child(
                        ui::button(SharedString::from(format!("{prefix}fold-{category}")))
                            .ghost()
                            .small()
                            .label(format!(
                                "{} {title}  ·  {have}/{}",
                                if unfolded { "▾" } else { "▸" },
                                inside.len()
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.open.remove(&fold_key) {
                                    this.open.insert(fold_key.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .when(unfolded, |r| r.child(tick));
                let mut body = vec![head.into_any_element()];
                if unfolded {
                    body.push(v_flex().children(rows).into_any_element());
                }
                ui::card(cx, None, body).into_any_element()
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn catalogue_bar(
        &self,
        cx: &mut Context<Self>,
        entries: &[Value],
        chosen: &BTreeSet<String>,
        busy: bool,
        ids: Vec<u64>,
        bulk: bool,
        id: u64,
    ) -> AnyElement {
        // Ticks for programs that are installed by now do not count.
        let names: Vec<String> = entries
            .iter()
            .filter(|e| e["installed"] != true && chosen.contains(&s(e, "name")))
            .map(|e| s(e, "name"))
            .collect();
        let installed = entries.iter().filter(|e| e["installed"] == true).count();
        let count = names.len();
        ui::card(
            cx,
            None,
            vec![
                ui::row()
                    .child(ui::text(
                        cx,
                        self.trf(
                            "installedOf",
                            &[
                                ("n", installed.to_string()),
                                ("m", entries.len().to_string()),
                            ],
                        ),
                    ))
                    .child(ui::badge(
                        if count > 0 { "good" } else { "" },
                        self.trf("ticked", &[("n", count.to_string())]),
                    ))
                    .child(div().flex_1())
                    .child(
                        ui::button(SharedString::from(format!("clear-programs-{bulk}-{id}")))
                            .xsmall()
                            .label(self.tr("clear"))
                            .disabled(chosen.is_empty())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if bulk {
                                    this.bulk_programs.clear();
                                } else {
                                    this.m.form(id).programs.clear();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::button(SharedString::from(format!("install-programs-{bulk}-{id}")))
                            .primary()
                            .label(format!("{} ({count})", self.tr("install")))
                            .disabled(names.is_empty() || busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.install_programs(ids.clone(), names.clone(), window, cx)
                            })),
                    )
                    .into_any_element(),
            ],
        )
        .into_any_element()
    }

    fn programs_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let refresh_busy = self.m.is_busy(id, "refresh");
        let controls = ui::row()
            .child(self.action_button(
                cx,
                id,
                "programs",
                &self.tr("loadCatalogue"),
                json!({}),
                true,
            ))
            .child(
                ui::button(SharedString::from(format!("refresh-programs-{id}")))
                    .label(self.tr("refreshIndexes"))
                    .loading(refresh_busy)
                    .disabled(refresh_busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let then: Cont = Box::new(move |twc, _, window, cx| {
                            twc.act(id, "programs", json!({}), window, cx)
                        });
                        this.run_refresh(id, then, window, cx);
                    })),
            );
        let mut out = vec![controls.into_any_element()];
        out.extend(self.status_for(
            cx,
            id,
            &[
                "programs",
                "refresh",
                "preview-programs",
                "install",
                "preview-remove",
                "remove",
            ],
        ));
        out.extend(self.repo_keys_card(id, cx));
        if let Some(done) = self.m.result(id, "install").cloned() {
            out.push(self.result_card(
                cx,
                &format!("install-{id}"),
                self.tr("installDone"),
                &s(&done, "text"),
                Some(self.tr("restartHint")),
            ));
        }
        if let Some(done) = self.m.result(id, "remove").cloned() {
            out.push(self.result_card(
                cx,
                &format!("remove-{id}"),
                self.tr("removeDone"),
                &s(&done, "text"),
                None,
            ));
        }
        let Some(entries) = self.m.result(id, "programs").map(list) else {
            return out;
        };
        let chosen = self.m.form(id).programs.clone();
        let busy = self.m.is_busy(id, "install") || self.m.is_busy(id, "preview-programs");
        out.push(self.catalogue_bar(cx, &entries, &chosen, busy, vec![id], false, id));
        out.push(ui::muted(cx, self.tr("programsNote")).into_any_element());
        out.extend(self.catalogue_list(cx, "prog-", &entries, &chosen, false, id));
        out
    }

    /// One catalogue for several servers: what each offers and has.
    fn bulk_catalogue(&mut self, cx: &mut Context<Self>, ids: &[u64]) -> Vec<AnyElement> {
        let loaded: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| self.m.result(*id, "programs").is_some())
            .collect();
        if loaded.is_empty() {
            return Vec::new();
        }
        let mut order: Vec<String> = Vec::new();
        let mut merged: Vec<(Value, usize, usize)> = Vec::new();
        for id in &loaded {
            for e in self.m.result(*id, "programs").map(list).unwrap_or_default() {
                let c = s(&e, "category");
                if !order.contains(&c) {
                    order.push(c);
                }
                match merged.iter_mut().find(|m| m.0["name"] == e["name"]) {
                    Some(m) => {
                        m.2 += 1;
                        m.1 += usize::from(e["installed"] == true);
                    }
                    None => merged.push((e.clone(), usize::from(e["installed"] == true), 1)),
                }
            }
        }
        merged.sort_by_key(|m| order.iter().position(|c| *c == s(&m.0, "category")));
        let entries: Vec<Value> = merged
            .into_iter()
            .map(|(mut e, have, offered)| {
                let mut notes = Vec::new();
                if have > 0 && have < offered {
                    notes.push(self.trf(
                        "haveOn",
                        &[("n", have.to_string()), ("m", offered.to_string())],
                    ));
                }
                if offered < loaded.len() {
                    notes.push(self.trf(
                        "offeredOn",
                        &[("n", offered.to_string()), ("m", loaded.len().to_string())],
                    ));
                }
                e["installed"] = json!(have == offered);
                e["note"] = json!(notes.join(", "));
                e
            })
            .collect();
        let busy = loaded
            .iter()
            .any(|id| self.m.is_busy(*id, "install") || self.m.is_busy(*id, "preview-programs"));
        let chosen = self.bulk_programs.clone();
        let mut out =
            vec![self.catalogue_bar(cx, &entries, &chosen, busy, loaded.clone(), true, 0)];
        out.push(ui::muted(cx, self.tr("programsNote")).into_any_element());
        out.extend(self.catalogue_list(cx, "bulk-prog-", &entries, &chosen, true, 0));
        out
    }

    // ------------------------------------------------------------ security

    pub fn apply_fix(
        &mut self,
        ids: Vec<u64>,
        fix: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut blocks = vec![Block::Heading(fix.clone())];
        for id in &ids {
            let user_auth = self
                .m
                .server(*id)
                .map(|s| (s["auth"].clone(), s["user"].clone()));
            let name = self.m.name(*id);
            if let Some((auth, user)) = user_auth {
                if fix == "ssh-password-off" && auth == "password" {
                    blocks.push(Block::Error(format!(
                        "{name}: {}",
                        self.tr("loginPasswordWarn")
                    )));
                }
                if fix == "ssh-root-login-off" && user == "root" {
                    blocks.push(Block::Error(format!(
                        "{name}: {}",
                        self.tr("loginRootWarn")
                    )));
                }
            }
            let preview = self
                .m
                .result(*id, "fixes")
                .map(list)
                .unwrap_or_default()
                .into_iter()
                .find(|f| s(f, "id") == fix)
                .map(|f| s(&f, "preview"));
            if let Some(p) = preview {
                blocks.push(Block::Pre(format!("{name}\n{p}")));
            }
        }
        if fix != "auto-updates-on" {
            blocks.push(Block::Banner(self.tr("autoUndo")));
        }
        let words: &[&str] = if fix == "ssh-password-off" {
            &["APPLY", "KEY LOGIN OK"]
        } else {
            &["APPLY"]
        };
        let targets = ids.clone();
        let done: Done = Box::new(move |twc, typed, window, cx| {
            let then: Cont = {
                let ids = targets.clone();
                Box::new(move |twc, _, window, cx| {
                    for id in &ids {
                        if twc.m.result(*id, "fixes").is_some() {
                            twc.act(*id, "fixes", json!({}), window, cx);
                        }
                    }
                })
            };
            twc.run(
                "fix-apply",
                &targets,
                json!({"fix": fix}),
                &typed,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(words, blocks, &ids, true, done, window, cx);
    }

    fn security_tab(
        &mut self,
        id: u64,
        _server: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "fixes", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &["fixes", "fix-apply", "fix-confirm", "fix-rollback"],
        ));
        out.push(self.compliance_card(id, cx));
        let Some(fixes) = self.m.result(id, "fixes").map(list) else {
            return out;
        };
        let applying = self.m.is_busy(id, "fix-apply");
        // The server's English text is the fallback for a fix this window has no text for.
        let say = |fix: &str, part: &str, fallback: String| {
            let key = format!("fx_{fix}_{part}");
            let text = self.tr(&key);
            if text == key { fallback } else { text }
        };
        let theme = cx.theme().clone();
        let cards: Vec<AnyElement> = fixes
            .iter()
            .map(|x| {
                let met = x["met"] == true;
                let fix_id = s(x, "id");
                let open_key = format!("fix-{id}-{fix_id}");
                let open = self.open.contains(&open_key);
                let title = say(&fix_id, "title", s(x, "title"));
                let header = h_flex()
                    .gap_3()
                    .items_center()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(200.)).child(ui::heading(cx, title)))
                    .child(if met {
                        ui::chip(theme.success, self.tr("fixReady"))
                    } else {
                        ui::chip(theme.warning, self.tr("fixBlocked"))
                    })
                    .child({
                        let fix_id = fix_id.clone();
                        ui::button(SharedString::from(format!("apply-fix-{id}-{fix_id}")))
                            .primary()
                            .small()
                            .label(self.tr("apply"))
                            .disabled(!met || applying)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_fix(vec![id], fix_id.clone(), window, cx)
                            }))
                    });
                let mut body = vec![header.into_any_element()];
                if !met {
                    body.push(ui::callout(cx, theme.warning, s(x, "reason")).into_any_element());
                }
                if !open {
                    // Closed: one line of what it does; everything else behind the button.
                    body.push(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(say(&fix_id, "effect", s(x, "effect")))
                            .into_any_element(),
                    );
                }
                body.push(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .when(!open, |d| d.hidden())
                        .child(
                            div()
                                .w(px(80.))
                                .flex_none()
                                .text_xs()
                                .text_color(theme.success)
                                .child(self.tr("effectLabel")),
                        )
                        .child(div().flex_1().min_w_0().text_sm().child(say(
                            &fix_id,
                            "effect",
                            s(x, "effect"),
                        )))
                        .into_any_element(),
                );
                body.push(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .when(!open, |d| d.hidden())
                        .child(
                            div()
                                .w(px(80.))
                                .flex_none()
                                .text_xs()
                                .text_color(theme.warning)
                                .child(self.tr("riskLabel")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(say(&fix_id, "risk", s(x, "risk"))),
                        )
                        .into_any_element(),
                );
                body.push(
                    ui::button(SharedString::from(format!("fix-preview-{id}-{fix_id}")))
                        .xsmall()
                        .ghost()
                        .label(if open {
                            self.tr("collapse")
                        } else {
                            self.tr("whatChanges")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open.remove(&open_key) {
                                this.open.insert(open_key.clone());
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                if open {
                    body.push(ui::pre(cx, s(x, "preview")).into_any_element());
                }
                ui::card(cx, None, body).into_any_element()
            })
            .collect();
        out.push(v_flex().w_full().gap_3().children(cards).into_any_element());
        out
    }

    // ------------------------------------------------------------ tuning

    fn tune_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                    .xsmall()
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

    fn comparison_card(&self, cx: &mut Context<Self>, data: &Value) -> AnyElement {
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

    pub fn measure(&mut self, id: u64, after: bool, window: &mut Window, cx: &mut Context<Self>) {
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

    fn apply_plan(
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

    // ------------------------------------------------------------ services, containers, history, report

    fn services_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "services", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["services", "restart"]));
        out.push(self.health_card(id, cx));
        out.push(self.all_services_card(id, cx));
        let Some(result) = self.m.result(id, "services").cloned() else {
            return out;
        };
        if let Some(error) = result["error"].as_str() {
            out.push(
                ui::banner(
                    cx,
                    format!("{} {error}", self.tr("needrestartMissing")),
                    false,
                )
                .into_any_element(),
            );
            return out;
        }
        let services = list(&result["services"]);
        if services.is_empty() {
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![ui::muted(cx, self.tr("noServices")).into_any_element()],
                )
                .into_any_element(),
            );
            return out;
        }
        let ticked = self.m.form(id).services.clone();
        let chosen: Vec<String> = services
            .iter()
            .map(|x| s(x, "name"))
            .filter(|n| ticked.contains(n))
            .collect();
        let rows: Vec<AnyElement> = services
            .iter()
            .map(|x| {
                let name = s(x, "name");
                let may = x["may_restart"] == true;
                let n = name.clone();
                ui::row()
                    .child(
                        self.checkbox(
                            format!("svc-{id}-{name}"),
                            ticked.contains(&name),
                            cx,
                            move |this, on| {
                                let f = this.m.form(id);
                                if on {
                                    f.services.insert(n.clone());
                                } else {
                                    f.services.remove(&n);
                                }
                            },
                        )
                        .disabled(!may),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(name),
                    )
                    .when(!may, |d| d.child(ui::muted(cx, self.tr("notRestartable"))))
                    .into_any_element()
            })
            .collect();
        let pick = chosen.clone();
        out.push(
            ui::card(
                cx,
                Some(self.tr("services")),
                vec![
                    v_flex().gap_1().children(rows).into_any_element(),
                    div()
                        .child(
                            ui::button(SharedString::from(format!("restart-{id}")))
                                .primary()
                                .label(self.tr("restart"))
                                .disabled(chosen.is_empty())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.restart_services(id, pick.clone(), window, cx)
                                })),
                        )
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        );
        out
    }

    fn restart_services(
        &mut self,
        id: u64,
        services: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = vec![
            Block::Pre(services.join("\n")),
            Block::Text(self.tr("restartWarn")),
        ];
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                twc.m.form(id).services.clear();
                twc.act(id, "services", json!({}), window, cx);
            });
            twc.run(
                "restart",
                &[id],
                json!({"services": services}),
                &words,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(&["RESTART"], blocks, &[id], true, done, window, cx);
    }

    fn history_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                                .xsmall()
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

    fn report_tab(&mut self, id: u64, server: &Value, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                        .xsmall()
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
    fn save_report(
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

    // ------------------------------------------------------------ several servers

    pub fn bulk_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                    this.upgrade(
                        ids.iter().map(|id| (*id, json!({"mode": mode}))).collect(),
                        window,
                        cx,
                    );
                }))
        };
        let upgrading = working(self, "preview-upgrade") || working(self, "upgrade");
        let mut fix_buttons = ui::row();
        for fix in [
            "auto-updates-on",
            "firewall-ufw",
            "ssh-password-off",
            "ssh-root-login-off",
        ] {
            let targets = ids.clone();
            fix_buttons = fix_buttons.child(
                ui::button(SharedString::from(format!("bulk-fix-{fix}")))
                    .xsmall()
                    .label(fix)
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
        let toolbar = ui::card(
            cx,
            None,
            vec![
                ui::row()
                    .child(b_check)
                    .child(b_diag)
                    .child(b_updates)
                    .child(b_refresh)
                    .child(b_sec)
                    .child(b_all)
                    .child(b_programs)
                    .into_any_element(),
                ui::row()
                    .child(ui::muted(cx, self.tr("fixAll")))
                    .child(fix_buttons)
                    .into_any_element(),
            ],
        );
        let mut out = vec![
            ui::heading(cx, self.trf("selected", &[("n", ids.len().to_string())]))
                .into_any_element(),
            toolbar.into_any_element(),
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
            let mut body = vec![
                ui::row()
                    .child(ui::heading(cx, s(&server, "name")))
                    .child(div().flex_1())
                    .child({
                        let id = *id;
                        ui::button(SharedString::from(format!("open-{id}")))
                            .xsmall()
                            .label(self.tr("open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(id);
                                this.checked.clear();
                                cx.notify();
                            }))
                    })
                    .into_any_element(),
            ];
            body.extend(self.bulk_job(cx, &server, job.as_ref()));
            cards.push(
                div()
                    .w(px(420.))
                    .child(ui::card(cx, None, body))
                    .into_any_element(),
            );
        }
        out.push(ui::row().items_start().children(cards).into_any_element());
        if self.catalogue {
            out.extend(self.bulk_catalogue(cx, &ids));
        }
        out
    }

    fn bulk_fix(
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

    fn bulk_job(
        &self,
        cx: &mut Context<Self>,
        server: &Value,
        job: Option<&Value>,
    ) -> Vec<AnyElement> {
        let id = server["id"].as_u64().unwrap_or_default();
        let mut out = Vec::new();
        if let Some(line) = crate::summary_line(server, self.lang()) {
            out.push(ui::muted(cx, line).into_any_element());
        }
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
                    out.push(
                        ui::finding(
                            cx,
                            &s(a, "severity"),
                            &tw_client::i18n::audit_text(self.lang(), a)
                                .map_or_else(|| s(a, "text"), |t| t.0),
                            None,
                            None,
                        )
                        .into_any_element(),
                    );
                }
            }
            "diagnose" => {
                let findings = list(&r["findings"]);
                if findings.is_empty() {
                    out.push(ui::muted(cx, self.tr("nothing")).into_any_element());
                }
                for x in &findings {
                    out.push(
                        ui::finding(cx, &s(x, "level").to_lowercase(), &s(x, "text"), None, None)
                            .into_any_element(),
                    );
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
                    out.push(ui::pre(cx, text.to_owned()).into_any_element());
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ small shared flows

    pub fn batches_push(&mut self, ids: Vec<u64>, then: Cont) {
        self.push_batch(ids, then);
    }

    /// `apt update` first, then `then`.
    pub fn run_refresh(
        &mut self,
        id: u64,
        then: Cont,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run("refresh", &[id], json!({}), &[], window, cx, Some(then));
    }
}

type Div2 = gpui::Div;

// ---------------------------------------------------------------- monitoring and containers

fn percent_chart(
    data: Vec<(usize, f64)>,
    id: &'static str,
    color: gpui::Hsla,
    unit: &'static str,
    top: Option<f64>,
) -> gpui::AnyElement {
    use gpui_component::chart::AreaChart;
    let fill = gpui::linear_gradient(
        180.,
        gpui::linear_color_stop(color.opacity(0.35), 0.),
        gpui::linear_color_stop(color.opacity(0.02), 1.),
    );
    let last = data.len().saturating_sub(1);
    let mut chart = AreaChart::new(data)
        .id(id)
        .x(move |(i, _)| format!("-{}s", (last - i) as u64 * crate::monitor::EVERY))
        .y(|(_, v)| *v)
        .stroke(color)
        .fill(fill)
        .natural()
        .x_axis(false)
        .tooltip_value(move |_, _, v| format!("{v:.1}{unit}").into());
    if let Some(top) = top {
        chart = chart.y_domain(0., top);
    }
    div().h(px(140.)).w_full().child(chart).into_any_element()
}

fn duo_chart(
    data: Vec<(usize, f64, f64)>,
    id: &'static str,
    colors: (gpui::Hsla, gpui::Hsla),
    names: (String, String),
) -> gpui::AnyElement {
    use gpui_component::chart::AreaChart;
    let fill = |c: gpui::Hsla| {
        gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(c.opacity(0.30), 0.),
            gpui::linear_color_stop(c.opacity(0.02), 1.),
        )
    };
    let last = data.len().saturating_sub(1);
    let chart = AreaChart::new(data)
        .id(id)
        .x(move |(i, _, _)| format!("-{}s", (last - i) as u64 * crate::monitor::EVERY))
        .y(|(_, a, _)| *a)
        .stroke(colors.0)
        .fill(fill(colors.0))
        .name(names.0)
        .y(|(_, _, b)| *b)
        .stroke(colors.1)
        .fill(fill(colors.1))
        .name(names.1)
        .natural()
        .x_axis(false)
        .tooltip_value(|_, _, v| crate::monitor::rate(v).into());
    div().h(px(140.)).w_full().child(chart).into_any_element()
}

impl Twc {
    #[allow(clippy::too_many_arguments)]
    fn graph_card(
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
            .rounded_xl()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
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
                                    .font_semibold()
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

    fn monitor_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (cpu_c, mem_c, net_c, io_c, conn_c, load_c) = (
            gpui::rgb(0x60a5fa).into(),
            gpui::rgb(0xa78bfa).into(),
            gpui::rgb(0x22d3ee).into(),
            gpui::rgb(0xfbbf24).into(),
            gpui::rgb(0x34d399).into(),
            gpui::rgb(0xf472b6).into(),
        );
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
                    format!("● {}", self.tr("live"))
                },
            ))
            .child(
                ui::button("monitor-pause")
                    .xsmall()
                    .label(self.tr(if paused { "resume" } else { "pause" }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.monitor_paused = !this.monitor_paused;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .children(
                [(40usize, "win2"), (100, "win5"), (200, "win10")].map(|(n, key)| {
                    ui::button(SharedString::from(format!("monitor-win-{n}")))
                        .xsmall()
                        .label(self.tr(key))
                        .when(window_points == n, |b| b.primary())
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

        let cards = [
            self.graph_card(
                cx,
                "cpu",
                cpu_c,
                format!("{} · {cpus}", self.tr("mCpu")),
                format!("{:.0}%", last.cpu),
                vec![],
                percent_chart(one(|p| p.cpu), "g-cpu", cpu_c, "%", Some(100.)),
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
                percent_chart(one(|p| p.mem), "g-mem", mem_c, "%", Some(100.)),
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
                percent_chart(one(|p| p.load), "g-load", load_c, "", None),
            ),
            self.graph_card(
                cx,
                "activity",
                conn_c,
                self.tr("mConns"),
                format!("{}", last.conns as u64),
                vec![],
                percent_chart(one(|p| p.conns), "g-conns", conn_c, "", None),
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
                                .font_semibold()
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
        out.push(ui::muted(cx, self.tr("monitorNote")).into_any_element());
        out
    }

    fn container_action(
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

    fn containers_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let _ = window;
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
                .xsmall()
                .label(format!("{} · {n}", self.tr(label)))
                .when(filter == key, |b| b.primary())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.cont_filter.insert(id, key);
                    cx.notify();
                }))
        }));
        out.push(
            ui::row()
                .child(tabs)
                .child(div().flex_1().min_w(px(200.)).child(Input::new(&search)))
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
                        .xsmall()
                        .ghost()
                        .when(logs_open, |b| b.primary())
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
                        .xsmall()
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
                        .xsmall()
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
                        .xsmall()
                        .ghost()
                        .danger()
                        .label(self.tr("cStop"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.container_action(id, n3.clone(), "stop", window, cx)
                        }))
                } else {
                    ui::button(SharedString::from(format!("c-start-{id}-{name}")))
                        .xsmall()
                        .primary()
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
                                                        .font_semibold()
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
                                                    .font_semibold()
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
                                                .xsmall()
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
                                                .xsmall()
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
                        .font_semibold()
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
        out
    }
}

impl Twc {
    fn log_inputs(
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

    fn logs_tab(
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
                    .xsmall()
                    .label(this.tr(key))
                    .when(current == value, |b| b.primary())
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
                    .child(div().flex_1().min_w(px(220.)).child(Input::new(&unit)))
                    .child(
                        ui::button(SharedString::from(format!("log-show-{id}")))
                            .primary()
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
                div().child(Input::new(&find)).into_any_element(),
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
                ui::button(SharedString::from(format!("log-marked-{id}")))
                    .xsmall()
                    .label(self.tr("logOnly"))
                    .when(only, |b| b.primary())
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

    /// Every server in one table: what its last check found.
    pub fn fleet_view(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let servers: Vec<Value> = self.m.servers().to_vec();
        let (bad, warn, good) = (cx.theme().danger, cx.theme().warning, cx.theme().success);
        let mut out = vec![
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(ui::icon_tile(
                    "layout-dashboard",
                    gpui::rgb(0x60a5fa).into(),
                    40.,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_semibold()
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
                .rounded_xl()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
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
                        .font_bold()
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
                                        .font_semibold()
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
    fn compare_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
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
        Some(
            ui::card(
                cx,
                Some(self.tr("cmpTitle")),
                vec![
                    ui::muted(cx, self.tr("cmpNote")).into_any_element(),
                    ui::table(cx, header, rows).into_any_element(),
                ],
            )
            .into_any_element(),
        )
    }

    /// Websites watched from this computer.
    fn sites_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
                            .xsmall()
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
                        .child(Input::new(&self.site_input)),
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

const TOOLS: [&str; 8] = [
    "ping", "dig", "whois", "trace", "port", "tls", "http", "iperf3",
];
const RECORDS: [&str; 8] = ["A", "AAAA", "MX", "NS", "TXT", "CNAME", "SOA", "ANY"];

impl Twc {
    /// The diagnosis tab: the sampling of the server, then the network tools.
    pub fn diagnose_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = self.diagnose_system_tab(id, window, cx);
        out.extend(self.tools_card(id, window, cx));
        out
    }

    fn tools_card(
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
                .xsmall()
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
            .child(div().flex_1().min_w(px(220.)).child(Input::new(&target)))
            .when(needs_port, |r| {
                r.child(div().w(px(100.)).child(Input::new(&port)))
            });
        if tool == "dig" {
            inputs = inputs.children(RECORDS.map(|rec| {
                ui::button(SharedString::from(format!("rec-{id}-{rec}")))
                    .xsmall()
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

    /// What removing a container would take, with the choices, once the plan has been read.
    fn removal_card(&mut self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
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

    fn cancel_removal(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        ui::button(SharedString::from(format!("del-cancel-{id}")))
            .label(self.tr("delCancel"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.removing.remove(&id);
                cx.notify();
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_removal(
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

/// 1536 → "1.5 KB"; for the sizes the disk tab shows.
fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

impl Twc {
    /// One consent window, then one action with its typed word.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn confirmed(
        &mut self,
        id: u64,
        action: &'static str,
        word: &'static str,
        params: Value,
        summary: String,
        then_reload: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = vec![Block::Pre(summary)];
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                twc.act(id, then_reload, json!({}), window, cx);
            });
            twc.run(action, &[id], params, &words, window, cx, Some(then));
        });
        self.consent(&[word], blocks, &[id], true, done, window, cx);
    }

    fn access_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "access", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["access", "firewall"]));
        let Some(a) = self.m.result(id, "access").cloned() else {
            out.extend(self.people_cards(id, window, cx));
            return out;
        };
        let theme = cx.theme().clone();
        // Accounts and their keys.
        let mut rows: Vec<AnyElement> = Vec::new();
        for u in list(&a["users"]) {
            let keys = list(&u["keys"]);
            let mut head = ui::row()
                .child(
                    div()
                        .min_w(px(110.))
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(s(&u, "name")),
                )
                .when(u["sudo"] == true, |r| {
                    r.child(ui::chip(theme.warning, self.tr("accSudo")))
                })
                .child(if u["password"] == true {
                    ui::chip(theme.warning, self.tr("accPass"))
                } else {
                    ui::chip(theme.success, self.tr("accNoPass"))
                })
                .child(ui::chip(
                    theme.primary,
                    self.trf("accKeys", &[("n", keys.len().to_string())]),
                ));
            head = head.child(ui::muted(cx, s(&u, "shell")));
            let mut col = v_flex().gap_1().py_1().child(head);
            for k in keys {
                col = col.child(
                    div()
                        .pl_4()
                        .truncate()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} {} {}{}",
                            s(&k, "kind"),
                            s(&k, "fingerprint"),
                            s(&k, "comment"),
                            if k["restricted"] == true {
                                format!("  ({})", self.tr("accRestricted"))
                            } else {
                                String::new()
                            }
                        )),
                );
            }
            rows.push(col.into_any_element());
        }
        out.push(ui::card(cx, Some(self.tr("accUsers")), rows).into_any_element());
        // SSH settings, the risky values marked.
        let ssh: Vec<(String, String)> = list(&a["ssh"])
            .iter()
            .filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned())))
            .collect();
        if !ssh.is_empty() {
            let mut body = vec![ui::pairs(cx, ssh.clone()).into_any_element()];
            for (k, v) in &ssh {
                if k == "permitrootlogin" && v == "yes" {
                    body.push(
                        ui::callout(cx, theme.danger, self.tr("accSshWarnRoot")).into_any_element(),
                    );
                }
                if k == "passwordauthentication" && v == "yes" {
                    body.push(
                        ui::callout(cx, theme.warning, self.tr("accSshWarnPass"))
                            .into_any_element(),
                    );
                }
            }
            out.push(ui::card(cx, Some(self.tr("accSsh")), body).into_any_element());
        }
        // Failures and fail2ban.
        let failed = a["failed_total"].as_u64().unwrap_or(0);
        let mut body = vec![if failed == 0 {
            ui::callout(cx, theme.success, self.tr("accNoFailed")).into_any_element()
        } else {
            ui::callout(
                cx,
                theme.warning,
                self.trf("accFailed", &[("n", failed.to_string())]),
            )
            .into_any_element()
        }];
        let top = list(&a["failed_top"]);
        if !top.is_empty() {
            body.push(
                ui::row()
                    .child(ui::muted(cx, self.tr("accTop")))
                    .children(top.iter().map(|p| {
                        ui::chip(
                            theme.warning,
                            format!("{} · {}", p[0].as_str().unwrap_or_default(), p[1]),
                        )
                    }))
                    .into_any_element(),
            );
        }
        body.push(match a["fail2ban"].as_str() {
            Some(text) => {
                ui::muted(cx, format!("{}: {text}", self.tr("accF2b"))).into_any_element()
            }
            None => ui::muted(cx, self.tr("accNoF2b")).into_any_element(),
        });
        out.push(ui::card(cx, Some(self.tr("accLoginsTitle")), body).into_any_element());
        let logins = strings(&a["logins"]);
        if !logins.is_empty() {
            out.push(
                ui::card(
                    cx,
                    Some(self.tr("accLogins")),
                    vec![ui::pre(cx, logins.join("\n")).into_any_element()],
                )
                .into_any_element(),
            );
        }
        out.push(self.firewall_card(id, &a["firewall"], window, cx));
        out.extend(self.people_cards(id, window, cx));
        out
    }

    fn firewall_card(
        &mut self,
        id: u64,
        fw: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let tool = s(fw, "tool");
        let active = fw["active"] == true;
        let (port, proto) = match self.access_form.get(&id) {
            Some((i, p)) => (i.clone(), *p),
            None => {
                let hint = self.tr("fwPort");
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
                self.access_form.insert(id, (input.clone(), "tcp"));
                (input, "tcp")
            }
        };
        let mut body = vec![
            ui::row()
                .child(ui::chip(
                    if active { theme.success } else { theme.warning },
                    format!(
                        "{tool} · {}",
                        self.tr(if tool == "none" {
                            "fwNone"
                        } else if active {
                            "fwOn"
                        } else {
                            "fwOff"
                        })
                    ),
                ))
                .into_any_element(),
        ];
        for r in list(&fw["rules"]) {
            let text = s(&r, "text");
            // Only a rule written as `port/protocol ALLOW IN` can be taken away from here.
            let spec = text
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned();
            let simple = spec
                .split_once('/')
                .is_some_and(|(p, pr)| p.parse::<u16>().is_ok() && ["tcp", "udp"].contains(&pr))
                && text.contains("ALLOW IN");
            let n = s(&r, "number");
            let remove = simple.then(|| {
                let (p, pr) = spec
                    .split_once('/')
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    .unwrap_or_default();
                ui::button(SharedString::from(format!("fw-del-{id}-{n}")))
                    .xsmall()
                    .ghost()
                    .danger()
                    .label(self.tr("fwRuleDel"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let number: u64 = p.parse().unwrap_or(0);
                        this.firewall_change(id, "delete", number, &pr, window, cx)
                    }))
            });
            body.push(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(text),
                    )
                    .children(remove)
                    .into_any_element(),
            );
        }
        if tool == "ufw" && active {
            let go = |action: &'static str, label: &str, danger: bool, cx: &mut Context<Self>| {
                let port = port.clone();
                let b = ui::button(SharedString::from(format!("fw-{action}-{id}")))
                    .small()
                    .label(label.to_owned());
                let b = if danger { b.danger() } else { b.primary() };
                b.on_click(cx.listener(move |this, _, window, cx| {
                    let number: u64 = port.read(cx).value().trim().parse().unwrap_or(0);
                    let proto = this.access_form.get(&id).map_or("tcp", |f| f.1);
                    this.firewall_change(id, action, number, proto, window, cx)
                }))
            };
            body.push(
                ui::row()
                    .items_center()
                    .child(div().w(px(110.)).child(Input::new(&port)))
                    .children(["tcp", "udp"].map(|p| {
                        ui::button(SharedString::from(format!("fw-proto-{id}-{p}")))
                            .xsmall()
                            .label(p)
                            .when(proto == p, |b| b.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = this.access_form.get_mut(&id) {
                                    f.1 = p;
                                }
                                cx.notify();
                            }))
                    }))
                    .child(go("allow", &self.tr("fwAllow"), false, cx))
                    .child(go("deny", &self.tr("fwDeny"), true, cx))
                    .child(go("delete", &self.tr("fwRemove"), true, cx))
                    .into_any_element(),
            );
            body.push(ui::muted(cx, self.tr("fwNote")).into_any_element());
        } else {
            body.push(ui::muted(cx, self.tr("fwNoUfw")).into_any_element());
        }
        ui::card(cx, Some(self.tr("fwTitle")), body).into_any_element()
    }

    fn firewall_change(
        &mut self,
        id: u64,
        action: &'static str,
        port: u64,
        proto: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = format!("{action} {port}/{proto}");
        let summary = self.trf("fwConfirm", &[("what", what)]);
        self.confirmed(
            id,
            "firewall",
            "FIREWALL",
            json!({"action": action, "port": port, "proto": proto}),
            summary,
            "access",
            window,
            cx,
        );
    }

    /// The system disk as a ring: what could go, by kind, what else is used, what is free.
    fn disk_ring(&self, d: &Value, cx: &mut Context<Self>) -> Option<AnyElement> {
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
    fn cleanup_card(&mut self, id: u64, d: &Value, cx: &mut Context<Self>) -> AnyElement {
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
                                    .xsmall()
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
                        .primary()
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

    fn disk_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            ui::row()
                .child(self.action_button(cx, id, "disk", &self.tr("load"), json!({}), true))
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["disk", "clean"]));
        let Some(d) = self.m.result(id, "disk").cloned() else {
            return out;
        };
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
                                    .font_semibold()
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
                                .font_semibold()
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
                        .xsmall()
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

    fn kernel_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                    .xsmall()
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

/// The maintenance cards: what has failed, the folder tree, log rotation, CIS fixes, backups.
impl Twc {
    /// A small button that asks for the word and then does one thing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask_button(
        &self,
        key: String,
        label: String,
        id: u64,
        action: &'static str,
        word: &'static str,
        params: Value,
        question: String,
        reload: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::button(SharedString::from(key))
            .xsmall()
            .label(label)
            .disabled(self.m.is_busy(id, action))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirmed(
                    id,
                    action,
                    word,
                    params.clone(),
                    question.clone(),
                    reload,
                    window,
                    cx,
                )
            }))
            .into_any_element()
    }

    fn cis_button(&self, id: u64, check: &Value, cx: &mut Context<Self>) -> Option<AnyElement> {
        let fix = check["fix"].as_str()?.to_owned();
        let (action, word, label) = if check["applied"] == true {
            ("cis-undo", "UNDO", self.tr("cisUndoBtn"))
        } else {
            ("cis-fix", "FIX", self.tr("cisFixBtn"))
        };
        let question = format!("{label}: {}", s(check, "title"));
        let button = self.ask_button(
            format!("cis-{id}-{fix}"),
            label,
            id,
            action,
            word,
            json!({"fix": fix}),
            question,
            "compliance",
            cx,
        );
        Some(div().child(button).into_any_element())
    }

    /// Shown after a refresh that could not check a repository because of its key.
    fn repo_keys_card(&mut self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = self
            .m
            .result(id, "refresh")
            .and_then(|r| r["text"].as_str())
            .and_then(|t| {
                t.lines()
                    .rev()
                    .find(|l| l.starts_with("Updated, except for"))
            })
            .filter(|l| l.contains("signing key"))?
            .to_owned();
        let mut body = vec![
            ui::banner(cx, self.tr("repoKeysNote"), false).into_any_element(),
            ui::muted(cx, note).into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["repo-keys"]));
        let button = self.ask_button(
            format!("repo-keys-{id}"),
            self.tr("repoKeysBtn"),
            id,
            "repo-keys",
            "KEY",
            json!({}),
            self.tr("repoKeysAsk"),
            "refresh",
            cx,
        );
        body.push(div().child(button).into_any_element());
        Some(ui::card(cx, None, body).into_any_element())
    }

    fn health_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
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
                                .child(div().text_sm().font_semibold().child(name.clone()))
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

    fn open_folder(&mut self, id: u64, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.act(id, "tree", json!({"path": path}), window, cx);
    }

    fn tree_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let go = |key: String, label: String, path: String, cx: &mut Context<Self>| {
            ui::button(SharedString::from(key))
                .xsmall()
                .label(label)
                .on_click(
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
                .child(div().font_semibold().child(here.clone()))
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
                        .xsmall()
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

    fn rotate_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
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

    /// Run something that needs no word, then read the backups again.
    fn backup_now(
        &mut self,
        id: u64,
        action: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then: Cont = Box::new(move |twc, jobs, window, cx| {
            if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                twc.toast(NotificationType::Success, outcome(job), window, cx);
            }
            twc.act(id, "backup", json!({}), window, cx);
        });
        self.run(action, &[id], json!({}), &[], window, cx, Some(then));
    }

    fn backup_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "backup", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &[
                "backup",
                "backup-setup",
                "backup-run",
                "backup-verify",
                "backup-restore",
                "backup-off",
            ],
        ));
        let Some(status) = self.m.result(id, "backup").cloned() else {
            return out;
        };
        out.push(ui::banner(cx, self.tr("bkWarn"), false).into_any_element());
        let paths = strings(&status["paths"]);
        if paths.is_empty() {
            // /etc and /home are ticked at the start; a tick that differs is kept in `open`.
            let mut chosen = Vec::new();
            let mut body = Vec::new();
            for (folder, usual) in [
                ("/etc", true),
                ("/home", true),
                ("/srv", false),
                ("/opt", false),
                ("/var/www", false),
                ("/root", false),
            ] {
                let flip = format!("bk-flip-{id}-{folder}");
                let on = usual != self.open.contains(&flip);
                if on {
                    chosen.push(folder.to_owned());
                }
                let tick = self.checkbox(format!("bk-{id}-{folder}"), on, cx, move |this, _| {
                    if !this.open.remove(&flip) {
                        this.open.insert(flip.clone());
                    }
                });
                body.push(ui::row().child(tick).child(folder).into_any_element());
            }
            let question = self.trf("bkAsk", &[("list", chosen.join(", "))]);
            if !chosen.is_empty() {
                body.push(
                    div()
                        .child(self.ask_button(
                            format!("bk-setup-{id}"),
                            self.tr("bkSetup"),
                            id,
                            "backup-setup",
                            "BACKUP",
                            json!({"paths": chosen, "keep": 7}),
                            question,
                            "backup",
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            out.push(ui::card(cx, Some(self.tr("bkFolders")), body).into_any_element());
        } else {
            let good = cx.theme().success;
            let run = ui::button(SharedString::from(format!("bk-run-{id}")))
                .primary()
                .label(self.tr("bkRun"))
                .loading(self.m.is_busy(id, "backup-run"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.backup_now(id, "backup-run", window, cx)
                }));
            let verify = ui::button(SharedString::from(format!("bk-verify-{id}")))
                .label(self.tr("bkVerify"))
                .loading(self.m.is_busy(id, "backup-verify"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.backup_now(id, "backup-verify", window, cx)
                }));
            let off = self.ask_button(
                format!("bk-off-{id}"),
                self.tr("bkOff"),
                id,
                "backup-off",
                "BACKUP",
                json!({}),
                self.tr("bkAskOff"),
                "backup",
                cx,
            );
            let body = vec![
                ui::callout(cx, good, self.trf("bkOn", &[("list", paths.join(", "))]))
                    .into_any_element(),
                ui::muted(cx, self.trf("bkNext", &[("when", s(&status, "next"))]))
                    .into_any_element(),
                ui::row()
                    .child(run)
                    .child(verify)
                    .child(off)
                    .into_any_element(),
            ];
            out.push(ui::card(cx, None, body).into_any_element());
        }
        let archives = list(&status["archives"]);
        let mut body = Vec::new();
        if archives.is_empty() {
            body.push(ui::muted(cx, self.tr("bkNone")).into_any_element());
        }
        for a in archives {
            let name = s(&a, "name");
            let question = self.trf("bkAskRestore", &[("name", name.clone())]);
            let button = self.ask_button(
                format!("bk-restore-{id}-{name}"),
                self.tr("bkRestore"),
                id,
                "backup-restore",
                "RESTORE",
                json!({"name": name}),
                question,
                "backup",
                cx,
            );
            body.push(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(ui::icon("archive", 14., cx.theme().muted_foreground))
                    .child(div().flex_1().text_sm().child(name))
                    .child(ui::muted(cx, stamp(a["time"].as_u64().unwrap_or(0))))
                    .child(ui::muted(cx, human(a["bytes"].as_u64().unwrap_or(0))))
                    .child(div().flex_none().child(button))
                    .into_any_element(),
            );
        }
        out.push(ui::card(cx, Some(self.tr("bkArchives")), body).into_any_element());
        out
    }
}

/// All services, and the people on the server.
impl Twc {
    fn all_services_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("svNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "svc-list", &self.tr("svLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(
            cx,
            id,
            &[
                "svc-list",
                "svc-log",
                "svc-start",
                "svc-stop",
                "svc-restart",
                "svc-enable",
                "svc-disable",
            ],
        ));
        let Some(services) = self.m.result(id, "svc-list").map(list) else {
            return ui::card(cx, Some(self.tr("svTitle")), body).into_any_element();
        };
        // The filter is kept as one of two marks in `open`; none means the running ones.
        let all = format!("sv-all-{id}");
        let failed = format!("sv-failed-{id}");
        let mode = if self.open.contains(&all) {
            "all"
        } else if self.open.contains(&failed) {
            "failed"
        } else {
            "running"
        };
        let mut filters = ui::row().gap_1();
        for (wanted, label) in [
            ("running", "svRunning"),
            ("failed", "svFailed"),
            ("all", "svAll"),
        ] {
            let (all, failed) = (all.clone(), failed.clone());
            let mut button = ui::button(SharedString::from(format!("sv-{wanted}-{id}")))
                .xsmall()
                .label(self.tr(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open.remove(&all);
                    this.open.remove(&failed);
                    if wanted == "all" {
                        this.open.insert(all.clone());
                    } else if wanted == "failed" {
                        this.open.insert(failed.clone());
                    }
                    cx.notify();
                }));
            if wanted == mode {
                button = button.primary();
            }
            filters = filters.child(button);
        }
        body.push(filters.into_any_element());
        let shown: Vec<&Value> = services
            .iter()
            .filter(|v| match mode {
                "running" => v["sub"] == "running",
                "failed" => v["state"] == "failed",
                _ => true,
            })
            .collect();
        if shown.is_empty() {
            body.push(ui::muted(cx, self.tr("svNone")).into_any_element());
        }
        let log_of = self.shown_log.get(&id).cloned().unwrap_or_default();
        let mut rows: Vec<AnyElement> = Vec::new();
        for v in shown {
            let name = s(v, "name");
            let active = v["state"] == "active";
            let (kind, state) = match (v["state"].as_str(), v["sub"].as_str()) {
                (Some("failed"), _) => ("serious", "svStFailed"),
                (_, Some("running")) => ("good", "svStRunning"),
                (Some("active"), _) => ("good", "svStDone"),
                _ => ("plain", "svStStopped"),
            };
            let mut actions: Vec<(&'static str, &'static str, &'static str)> = Vec::new();
            if v["controllable"] == true {
                if active {
                    actions.push(("svc-restart", "RESTART", "hlRestart"));
                    if v["stoppable"] == true {
                        actions.push(("svc-stop", "STOP", "svStop"));
                    }
                } else {
                    actions.push(("svc-start", "START", "svStart"));
                }
                if v["boot"] == "disabled" {
                    actions.push(("svc-enable", "ENABLE", "svEnable"));
                } else if v["boot"] == "enabled" && v["stoppable"] == true {
                    actions.push(("svc-disable", "DISABLE", "svDisable"));
                }
            }
            let mut columns: [Option<AnyElement>; 3] = [None, None, None];
            for (action, word, label) in actions {
                let label = self.tr(label);
                let column = match action {
                    "svc-restart" | "svc-start" => 0,
                    "svc-stop" => 1,
                    _ => 2,
                };
                let button = self.ask_button(
                    format!("{action}-{id}-{name}"),
                    label.clone(),
                    id,
                    action,
                    word,
                    json!({"name": name}),
                    format!("{label}: {name}"),
                    "svc-list",
                    cx,
                );
                columns[column] = Some(button.into_any_element());
            }
            // A button keeps to the top of what holds it, so each sits in a box of its own,
            // and the box is what the row centres.
            let mut buttons = ui::row().gap_1().flex_none().flex_nowrap();
            for (width, button) in [112., 100., 128.].into_iter().zip(columns) {
                buttons = buttons.child(h_flex().w(px(width)).justify_center().children(button));
            }
            let target = name.clone();
            let log_button = ui::button(SharedString::from(format!("sv-log-{id}-{name}")))
                .xsmall()
                .ghost()
                .label(self.tr(if log_of == name { "dkHide" } else { "svLog" }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.shown_log.get(&id) == Some(&target) {
                        this.shown_log.remove(&id);
                        cx.notify();
                    } else {
                        this.shown_log.insert(id, target.clone());
                        this.act(id, "svc-log", json!({"name": target}), window, cx);
                    }
                }));
            let mut row = v_flex().w_full().gap_1().py_1().child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(
                        h_flex()
                            .w(px(84.))
                            .flex_none()
                            .child(ui::badge(kind, self.tr(state))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(name.clone()))
                            .child(ui::muted(cx, s(v, "about")).text_xs().truncate()),
                    )
                    .child(buttons)
                    .child(
                        h_flex()
                            .w(px(60.))
                            .flex_none()
                            .justify_center()
                            .child(log_button),
                    ),
            );
            if log_of == name
                && let Some(text) = self
                    .m
                    .result(id, "svc-log")
                    .and_then(|r| r["text"].as_str())
            {
                row = row.child(ui::log(cx, text));
            }
            rows.push(row.into_any_element());
        }
        if !rows.is_empty() {
            body.push(
                div()
                    .w_full()
                    .max_h(px(480.))
                    .overflow_y_scrollbar()
                    .child(v_flex().w_full().gap_1().pr_4().children(rows))
                    .into_any_element(),
            );
        }
        ui::card(cx, Some(self.tr("svTitle")), body).into_any_element()
    }

    /// The boxes of the people card: name, key, passphrase, folder, owner, group.
    fn people_inputs(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Entity<InputState>> {
        if let Some(inputs) = self.people_inputs.get(&id) {
            return inputs.clone();
        }
        let inputs: Vec<Entity<InputState>> = [
            "ppName", "ppKey", "ppPhrase", "ppFolder", "ppOwner", "ppGroup",
        ]
        .into_iter()
        .map(|hint| {
            let hint = self.tr(hint);
            let masked = hint == self.tr("ppPhrase");
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(masked))
        })
        .collect();
        self.people_inputs.insert(id, inputs.clone());
        inputs
    }

    fn people_cards(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let inputs = self.people_inputs(id, window, cx);
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("ppNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "accounts", &self.tr("load"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(
            cx,
            id,
            &[
                "accounts",
                "account-add",
                "account-key",
                "account-group",
                "account-lock",
            ],
        ));
        if let Some(found) = self.m.result(id, "accounts").cloned() {
            let groups = strings(&found["groups"]);
            for u in list(&found["users"]) {
                let name = s(&u, "name");
                let root = u["uid"] == 0;
                let mine = strings(&u["groups"]);
                let locked = u["locked"] == true;
                let mut row = ui::row()
                    .child(div().min_w(px(110.)).font_semibold().child(name.clone()))
                    .child(ui::muted(
                        cx,
                        self.trf(
                            "accKeys",
                            &[("n", u["keys"].as_u64().unwrap_or(0).to_string())],
                        ),
                    ));
                if locked {
                    row = row.child(ui::badge("serious", self.tr("ppLocked")));
                }
                if !root {
                    // A group the person is in is bright; pressing it takes them out.
                    for group in &groups {
                        let member = mine.contains(group);
                        let question = self.trf(
                            if member { "ppAskOut" } else { "ppAskIn" },
                            &[("name", name.clone()), ("group", group.clone())],
                        );
                        let mut button =
                            ui::button(SharedString::from(format!("pp-g-{id}-{name}-{group}")))
                                .xsmall()
                                .label(group.clone());
                        button = if member {
                            button.primary()
                        } else {
                            button.ghost()
                        };
                        let params = json!({"name": name, "group": group, "remove": member});
                        row =
                            row.child(button.on_click(cx.listener(move |this, _, window, cx| {
                                this.confirmed(
                                    id,
                                    "account-group",
                                    "CHANGE",
                                    params.clone(),
                                    question.clone(),
                                    "accounts",
                                    window,
                                    cx,
                                )
                            })));
                    }
                    let (word, label) = if locked {
                        ("UNLOCK", "ppUnlock")
                    } else {
                        ("LOCK", "ppLock")
                    };
                    let label = self.tr(label);
                    row = row.child(self.ask_button(
                        format!("pp-lock-{id}-{name}"),
                        label.clone(),
                        id,
                        "account-lock",
                        word,
                        json!({"name": name, "unlock": locked}),
                        format!("{label}: {name}"),
                        "accounts",
                        cx,
                    ));
                }
                body.push(v_flex().w_full().py_1().child(row).into_any_element());
            }
        }
        let mut out = vec![ui::card(cx, Some(self.tr("ppTitle")), body).into_any_element()];

        // A new person, or one more key. The key is pasted, or made here.
        let sudo = format!("pp-sudo-{id}");
        let with_sudo = self.open.contains(&sudo);
        let tick = {
            let sudo = sudo.clone();
            self.checkbox(
                format!("pp-sudo-box-{id}"),
                with_sudo,
                cx,
                move |this, on| {
                    if on {
                        this.open.insert(sudo.clone());
                    } else {
                        this.open.remove(&sudo);
                    }
                },
            )
        };
        let (name_box, key_box, phrase_box) =
            (inputs[0].clone(), inputs[1].clone(), inputs[2].clone());
        let generate = {
            let (name_box, key_box, phrase_box) =
                (name_box.clone(), key_box.clone(), phrase_box.clone());
            ui::button(SharedString::from(format!("pp-gen-{id}")))
                .label(self.tr("ppGenerate"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let name = name_box.read(cx).value().trim().to_owned();
                    let phrase = phrase_box.read(cx).value().to_string();
                    let dir = tw_client::ssh::home().join(".ssh");
                    match tw_client::keys::generate(&dir, &name, &phrase) {
                        Ok((path, public)) => {
                            key_box.update(cx, |input, cx| input.set_value(public, window, cx));
                            let text = this.trf("ppMade", &[("path", path.display().to_string())]);
                            this.toast(NotificationType::Success, text, window, cx);
                        }
                        Err(e) => this.error(e, window, cx),
                    }
                }))
        };
        let send = |this: &Self, action: &'static str, label: &str, cx: &mut Context<Self>| {
            let (name_box, key_box) = (name_box.clone(), key_box.clone());
            ui::button(SharedString::from(format!("pp-{action}-{id}")))
                .label(this.tr(label))
                .loading(this.m.is_busy(id, action))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let name = name_box.read(cx).value().trim().to_owned();
                    let key = key_box.read(cx).value().trim().to_owned();
                    if name.is_empty() || key.is_empty() {
                        let text = this.tr("ppNeed");
                        return this.error(text, window, cx);
                    }
                    let sudo = action == "account-add" && with_sudo;
                    let mut question = this.trf(
                        if action == "account-add" {
                            "ppAskAdd"
                        } else {
                            "ppAskKey"
                        },
                        &[("name", name.clone())],
                    );
                    if sudo {
                        question.push('\n');
                        question.push_str(&this.tr("ppAskSudo"));
                    }
                    let params = json!({"name": name, "key": key, "sudo": sudo});
                    this.confirmed(id, action, "ADD", params, question, "accounts", window, cx)
                }))
        };
        let add = send(self, "account-add", "ppAdd", cx).primary();
        let add_key = send(self, "account-key", "ppAddKey", cx);
        let body = vec![
            ui::muted(cx, self.tr("ppNewNote")).into_any_element(),
            Input::new(&name_box).into_any_element(),
            Input::new(&key_box).into_any_element(),
            ui::row()
                .child(div().w(px(260.)).child(Input::new(&phrase_box)))
                .child(generate)
                .into_any_element(),
            ui::row()
                .child(tick)
                .child(div().text_sm().child(self.tr("ppSudo")))
                .into_any_element(),
            ui::row().child(add).child(add_key).into_any_element(),
        ];
        out.push(ui::card(cx, Some(self.tr("ppNew")), body).into_any_element());

        // Who may read and write a folder.
        let (folder_box, owner_box, group_box) =
            (inputs[3].clone(), inputs[4].clone(), inputs[5].clone());
        let mut buttons = ui::row();
        for (access, label) in [
            ("private", "ppPrivate"),
            ("team", "ppTeam"),
            ("public", "ppPublic"),
        ] {
            let (folder_box, owner_box, group_box) =
                (folder_box.clone(), owner_box.clone(), group_box.clone());
            buttons = buttons.child(
                ui::button(SharedString::from(format!("pp-{access}-{id}")))
                    .label(self.tr(label))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let path = folder_box.read(cx).value().trim().to_owned();
                        let owner = owner_box.read(cx).value().trim().to_owned();
                        let mut group = group_box.read(cx).value().trim().to_owned();
                        if group.is_empty() {
                            group = owner.clone();
                        }
                        if path.is_empty() || owner.is_empty() {
                            let text = this.tr("ppNeedFolder");
                            return this.error(text, window, cx);
                        }
                        let question = this.trf(
                            "ppAskPerms",
                            &[
                                ("path", path.clone()),
                                ("who", format!("{owner}:{group}")),
                                ("access", this.tr(label)),
                            ],
                        );
                        let params = json!({
                            "path": path, "owner": owner, "group": group, "access": access
                        });
                        this.confirmed(
                            id,
                            "account-perms",
                            "CHANGE",
                            params,
                            question,
                            "accounts",
                            window,
                            cx,
                        )
                    })),
            );
        }
        let mut body = vec![
            ui::muted(cx, self.tr("ppPermsNote")).into_any_element(),
            Input::new(&folder_box).into_any_element(),
            ui::row()
                .child(div().w(px(200.)).child(Input::new(&owner_box)))
                .child(div().w(px(200.)).child(Input::new(&group_box)))
                .into_any_element(),
            buttons.into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["account-perms"]));
        out.push(
            ui::card(cx, Some(self.tr("ppPerms")), body)
                .text_color(theme.foreground)
                .into_any_element(),
        );
        out
    }
}
