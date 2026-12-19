//! What each tab of a server shows and does. A port of the first (web) interface, tab by tab.
mod backup;
mod netmap;
pub(crate) use netmap::NetView;
mod containers;
mod diagnose;
mod disk;
mod fleet;
mod kernel;
mod monitoring;
mod overview;
mod programs;
mod security;
mod services;
mod tuning;
mod tunnels;
mod updates;
mod vpn;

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
    ActiveTheme, Disableable, Sizable,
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
        "processes" => ("activity", 0x67e8f9),
        "web" => ("globe", 0x86efac),
        "schedule" => ("calendar", 0xfde68a),
        "kernel" => ("cpu", 0xa3e635),
        "history" => ("clock", 0x94a3b8),
        _ => ("file-text", 0xc4b5fd),
    }
}

/// What the overview found that a person may act on.
pub(crate) struct Todo {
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
            "backup" => self.backup_tab(id, window, cx),
            "files" => self.files_tab(id, window, cx),
            "terminal" => self.terminal_tab(id, window, cx),
            "alerts" => self.alerts_tab(id, window, cx),
            "processes" => self.processes_tab(id, cx),
            "web" => self.web_tab(id, window, cx),
            "schedule" => self.schedule_tab(id, window, cx),
            "kernel" => self.kernel_tab(id, window, cx),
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
        let (icon, _) = tab_look(tab);
        h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .pb_1()
            .child(ui::icon_tile(icon, cx.theme().primary, 40.))
            .child(
                // Takes what is left of the width and no more: long lines wrap.
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(gpui::FontWeight::LIGHT)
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
            .when(primary, |b| b.outline());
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
        let kind = job["kind"].as_str().unwrap_or_default();
        if matches!(kind, "dns" | "refused" | "timeout" | "noroute" | "reset") {
            text = format!("{}\n{}", self.tr(&format!("hint_{kind}")), text);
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

    /// Asks for the word, restarts the server and says what to do next.
    pub(crate) fn reboot_button(&self, id: u64, key: &str, cx: &mut Context<Self>) -> Button {
        ui::button(SharedString::from(format!("reboot-{key}-{id}")))
            .danger()
            .label(self.tr("rbNow"))
            .loading(self.m.is_busy(id, "reboot"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let question = this.trf("rbAsk", &[("name", this.m.name(id))]);
                let done: Done = Box::new(move |twc, words, window, cx| {
                    let then: Cont = Box::new(move |twc, jobs, window, cx| {
                        if jobs.first().is_some_and(|j| j["state"] == "done") {
                            let text = twc.tr("rbDone");
                            twc.toast(NotificationType::Success, text, window, cx);
                        }
                    });
                    twc.run("reboot", &[id], json!({}), &words, window, cx, Some(then));
                });
                this.consent(
                    &["REBOOT"],
                    vec![Block::Pre(question)],
                    &[id],
                    true,
                    done,
                    window,
                    cx,
                );
            }))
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
            .cursor_pointer()
            .checked(on)
            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                change(this, *v);
                cx.notify();
            }))
    }

    // ------------------------------------------------------------ overview

    // ------------------------------------------------------------ diagnosis

    // ------------------------------------------------------------ updates

    // ------------------------------------------------------------ programs

    // ------------------------------------------------------------ security

    // ------------------------------------------------------------ tuning

    // ------------------------------------------------------------ services, containers, history, report

    // ------------------------------------------------------------ several servers

    // ------------------------------------------------------------ small shared flows
}

type Div2 = gpui::Div;

// ---------------------------------------------------------------- monitoring and containers

fn percent_chart(
    cx: &gpui_component::Theme,
    data: Vec<(usize, f64)>,
    _id: &'static str,
    color: gpui::Hsla,
    unit: &'static str,
    top: Option<f64>,
) -> gpui::AnyElement {
    let _ = unit;
    let values = data.into_iter().map(|(_, v)| v).collect();
    let line = crate::chart::Line { values, color };
    match top {
        Some(_) => crate::chart::area(cx, vec![line], top, 1., |v| format!("{v:.0}%"), 140.),
        None => crate::chart::area(cx, vec![line], None, 4., |v| format!("{}", v.round()), 140.),
    }
}

fn duo_chart(
    cx: &gpui_component::Theme,
    data: Vec<(usize, f64, f64)>,
    _id: &'static str,
    colors: (gpui::Hsla, gpui::Hsla),
    _names: (String, String),
) -> gpui::AnyElement {
    let a = data.iter().map(|d| d.1).collect();
    let b = data.iter().map(|d| d.2).collect();
    crate::chart::area(
        cx,
        vec![
            crate::chart::Line {
                values: a,
                color: colors.0,
            },
            crate::chart::Line {
                values: b,
                color: colors.1,
            },
        ],
        None,
        1024.,
        crate::monitor::rate,
        140.,
    )
}

const TOOLS: [&str; 8] = [
    "ping", "dig", "whois", "trace", "port", "tls", "http", "iperf3",
];
const RECORDS: [&str; 8] = ["A", "AAAA", "MX", "NS", "TXT", "CNAME", "SOA", "ANY"];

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
                match jobs.first() {
                    Some(job) if job["state"] == "done" => {
                        let text = outcome(job);
                        // Never an empty toast: the person must see that it was done.
                        let text = if text.is_empty() {
                            twc.tr("doneShort")
                        } else {
                            text
                        };
                        twc.toast(NotificationType::Success, text, window, cx);
                    }
                    // A failure was only in a banner somewhere up the page, out of sight.
                    Some(job) if job["state"] == "failed" => {
                        let text = job["error"].as_str().unwrap_or_default().to_owned();
                        twc.toast(NotificationType::Error, text, window, cx);
                    }
                    _ => {}
                }
                twc.act(id, then_reload, json!({}), window, cx);
            });
            twc.run(action, &[id], params, &words, window, cx, Some(then));
        });
        self.consent(&[word], blocks, &[id], true, done, window, cx);
    }
}

/// The maintenance cards: what has failed, the folder tree, log rotation, CIS fixes, backups.
impl Twc {
    /// Like `ask_button`, for what removes something: a quiet red label.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask_danger(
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
        ui::row()
            .child(
                ui::button(SharedString::from(key))
                    .label(label)
                    .ghost()
                    .danger()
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
                    })),
            )
            .into_any_element()
    }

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
        // In its own row: a button in a column would stretch across the whole card.
        ui::row()
            .child(
                ui::button(SharedString::from(key))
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
                    })),
            )
            .into_any_element()
    }
}
