//! Background jobs for the TUI with visible progress, plus the structured cards shown after them.
use crate::{
    HostScan, Recommendation,
    audit::{self, AuditItem, Severity},
    tui_theme::{ACCENT, DIM, GOOD, WARN, alert, glyph, panel, smooth_bar},
};
use anyhow::Result;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Instant,
};

pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[derive(Clone, Default)]
pub struct Progress {
    pub labels: Vec<String>,
    /// Number of finished steps; the step at this index is the one running now.
    pub done: usize,
}
pub type Shared = Arc<Mutex<Progress>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Measure { after: bool },
    Check,
    Plan,
}

pub struct CheckData {
    pub host: HostScan,
    pub audit: Vec<AuditItem>,
}

pub struct PlanData {
    pub plan: Vec<Recommendation>,
    pub preview: String,
    pub counts: [usize; 4],
    pub baseline_ready: bool,
}

pub enum Output {
    Measure(Result<String>),
    Check(Box<CheckData>),
    Plan(Box<Result<PlanData>>),
}

pub struct Job {
    pub rx: mpsc::Receiver<Output>,
    pub kind: Kind,
    pub started: Instant,
    pub progress: Shared,
}

fn shared(labels: &[&str]) -> Shared {
    Arc::new(Mutex::new(Progress {
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        done: 0,
    }))
}
fn set_done(p: &Shared, done: usize) {
    if let Ok(mut g) = p.lock() {
        g.done = done;
    }
}

pub fn spawn_check() -> Job {
    let labels = [
        "Scanning the system: OS, CPU, memory, disks, network, services",
        "Security: SSH settings",
        "Security: pending updates (the slow one)",
        "Security: automatic updates",
        "Security: file permissions",
        "Evaluating the findings",
    ];
    let progress = shared(&labels);
    let (tx, rx) = mpsc::channel();
    let p = progress.clone();
    thread::spawn(move || {
        let host = crate::scan_host();
        set_done(&p, 1);
        let facts = audit::gather_with(Path::new("/"), &mut |phase| {
            let idx = 1 + audit::GATHER_PHASES
                .iter()
                .position(|x| *x == phase)
                .unwrap_or(0);
            set_done(&p, idx);
        });
        set_done(&p, 5);
        let items = audit::audit(&host, &facts);
        set_done(&p, 6);
        let _ = tx.send(Output::Check(Box::new(CheckData { host, audit: items })));
    });
    Job {
        rx,
        kind: Kind::Check,
        started: Instant::now(),
        progress,
    }
}

pub fn spawn_plan(id: String, host: HostScan) -> Job {
    let is_node = crate::wizard::is_node_profile(crate::wizard::canonical_profile(&id));
    let mut labels = vec![
        "Loading the profile",
        "Matching the profile rules with what the scan found",
    ];
    if is_node {
        labels.push("Reading Ethereum clients (read-only, loopback only)");
    }
    labels.push("Preparing the preview");
    let progress = shared(&labels);
    let (tx, rx) = mpsc::channel();
    let p = progress.clone();
    thread::spawn(move || {
        let out = (|| -> Result<PlanData> {
            let profile = crate::wizard::load_profile(&id)?;
            set_done(&p, 1);
            let plan = crate::build_plan(&profile, &host);
            let mut preview = crate::report::render_profile(&profile, &host, &plan);
            set_done(&p, 2);
            if is_node {
                let node = crate::node::scan_node();
                preview.push_str(&format!(
                    "\n{}{}",
                    crate::node::render(&node, false),
                    crate::node::live_report(&node)
                ));
                set_done(&p, 3);
            }
            preview.push_str(&crate::wizard::glossary_for(&preview));
            let baseline_ready = crate::bench::load_baseline(Path::new("/"))
                .is_ok_and(|b| crate::bench::matches_host(&b, &host) && !b.baseline_id.is_empty());
            let counts = parse_counts(&preview);
            Ok(PlanData {
                plan,
                preview,
                counts,
                baseline_ready,
            })
        })();
        let _ = tx.send(Output::Plan(Box::new(out)));
    });
    Job {
        rx,
        kind: Kind::Plan,
        started: Instant::now(),
        progress,
    }
}

pub fn spawn_measure(after: bool, options: crate::bench::Options) -> Job {
    let progress = shared(&["Running the tests, five runs each"]);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let out = crate::tui::ensure_root()
            .and_then(|_| crate::bench::run_approved(Path::new("/"), &options, after));
        let _ = tx.send(Output::Measure(out));
    });
    Job {
        rx,
        kind: Kind::Measure { after },
        started: Instant::now(),
        progress,
    }
}

/// Counts from the plan headings: Apply, Already configured, Not supported, Dangerous.
pub fn parse_counts(text: &str) -> [usize; 4] {
    let mut out = [0; 4];
    for line in text.lines() {
        for (i, prefix) in [
            "Apply (",
            "Already configured (",
            "Not supported (",
            "Dangerous",
        ]
        .iter()
        .enumerate()
        {
            if let Some(rest) = line.trim().strip_prefix(prefix) {
                let digits: String = rest
                    .chars()
                    .skip_while(|c| !c.is_ascii_digit())
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(n) = digits.parse() {
                    out[i] = n;
                }
            }
        }
    }
    out
}

fn spin(tick: usize) -> &'static str {
    SPINNER[tick % SPINNER.len()]
}

/// A panel with a progress gauge and a checklist of what is being checked.
pub fn render_job(frame: &mut Frame, area: Rect, job: &Job, tick: usize) {
    let prog = job.progress.lock().map(|g| g.clone()).unwrap_or_default();
    let secs = job.started.elapsed().as_secs();
    let (title, what) = match job.kind {
        Kind::Check => (
            "Checking the server",
            "Reading the system. Nothing is changed.",
        ),
        Kind::Plan => (
            "Preparing the plan",
            "Matching the profile with this server. Nothing is changed.",
        ),
        Kind::Measure { after: false } => (
            "Measuring the baseline",
            "The server is under test load. Nothing is changed.",
        ),
        Kind::Measure { after: true } => (
            "Measuring after the change",
            "The server is under test load. Nothing is changed.",
        ),
    };
    let total = prog.labels.len().max(1);
    let width = (area.width as usize).saturating_sub(36).clamp(16, 50);
    let bar: Vec<Span> = if matches!(job.kind, Kind::Measure { .. }) {
        let pos = tick % (width * 2 - 2);
        let pos = if pos < width {
            pos
        } else {
            width * 2 - 2 - pos
        };
        (0..width)
            .map(|i| {
                let d = i.abs_diff(pos);
                let (c, color) = match d {
                    0 => ('█', Color::Rgb(210, 255, 245)),
                    1 => ('▓', ACCENT),
                    2 => ('▒', ACCENT),
                    _ => ('░', DIM),
                };
                Span::styled(c.to_string(), Style::default().fg(color))
            })
            .collect()
    } else {
        smooth_bar((prog.done as f64 + 0.35) / total as f64, width, tick)
    };
    let mut lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                format!("  {} ", spin(tick)),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(title, Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("   {:02}:{:02}", secs / 60, secs % 60),
                Style::default().fg(WARN),
            ),
        ]),
        Line::from(Span::styled(
            format!("    {what}"),
            Style::default().fg(DIM),
        )),
        Line::from(""),
    ];
    let mut gauge = vec![Span::raw("    ")];
    gauge.extend(bar);
    if matches!(job.kind, Kind::Measure { .. }) {
        gauge.push(Span::styled("  working…", Style::default().fg(DIM)));
    } else {
        gauge.push(Span::styled(
            format!(
                "  {} of {total} · {}%",
                prog.done.min(total),
                prog.done.min(total) * 100 / total
            ),
            Style::default().fg(GOOD).add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::from(gauge));
    lines.push(Line::from(""));
    for (i, label) in prog.labels.iter().enumerate() {
        let (mark, style) = if matches!(job.kind, Kind::Measure { .. }) {
            (spin(tick).to_owned(), Style::default().fg(ACCENT))
        } else if i < prog.done {
            (glyph::ok().to_owned(), Style::default().fg(GOOD))
        } else if i == prog.done {
            (
                spin(tick).to_owned(),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )
        } else {
            ("·".to_owned(), Style::default().fg(DIM))
        };
        lines.push(Line::from(vec![
            Span::styled(format!("    {mark} "), style),
            Span::styled(label.clone(), style),
        ]));
    }
    if matches!(job.kind, Kind::Measure { .. }) {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled("    Five runs per test; this can take several minutes. Keys are ignored until it ends.", Style::default().fg(DIM))));
    }
    frame.render_widget(Paragraph::new(lines).block(alert(title, WARN)), area);
}

fn kv(label: &str, value: Vec<Span<'static>>) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!(" {label:<10}"),
        Style::default().fg(DIM),
    )];
    spans.extend(value);
    Line::from(spans)
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn counts_of(items: &[AuditItem]) -> (usize, usize) {
    (
        items
            .iter()
            .filter(|i| i.severity == Severity::Problem)
            .count(),
        items
            .iter()
            .filter(|i| i.severity == Severity::Warn)
            .count(),
    )
}

/// "This server" card for the start screen.
pub fn server_card(check: &CheckData) -> Vec<Line<'static>> {
    let h = &check.host;
    let (problems, warnings) = counts_of(&check.audit);
    let ram = h
        .memory_total_kib
        .map(|k| format!("{:.1} GiB RAM", k as f64 / 1024.0 / 1024.0))
        .unwrap_or_default();
    let cpu = h.cpu_model.clone().unwrap_or_else(|| "CPU unknown".into());
    let mut lines = vec![
        kv(
            "System",
            vec![Span::raw(h.os.clone().unwrap_or_else(|| "unknown".into()))],
        ),
        kv(
            "Kernel",
            vec![Span::raw(format!(
                "{} · {}",
                h.kernel.clone().unwrap_or_default(),
                h.architecture
            ))],
        ),
        kv(
            "CPU",
            vec![Span::raw(format!(
                "{} · {} cores · {ram}",
                cpu,
                h.cpu_count.unwrap_or(0)
            ))],
        ),
    ];
    lines.push(match &h.virtualization {
        Some(v) => kv(
            "Type",
            vec![
                Span::styled(
                    if v.starts_with("hypervisor detected") {
                        "virtual machine".to_owned()
                    } else {
                        format!("virtual machine ({v})")
                    },
                    Style::default().fg(WARN),
                ),
                Span::styled(
                    " · hardware-only tuning stays off",
                    Style::default().fg(DIM),
                ),
            ],
        ),
        None => kv(
            "Type",
            vec![Span::styled("bare metal", Style::default().fg(GOOD))],
        ),
    });
    lines.push(kv(
        "Network",
        vec![Span::raw(format!(
            "{} listening ports · {} interfaces",
            h.listening_ports.len(),
            h.interfaces.len()
        ))],
    ));
    lines.push(kv(
        "Platform",
        vec![if h.supported_platform {
            Span::styled(
                format!("{} supported", glyph::ok()),
                Style::default().fg(GOOD),
            )
        } else {
            Span::styled(
                format!(
                    "{} outside the tested list; nothing will be changed",
                    glyph::bad()
                ),
                Style::default().fg(Color::Red),
            )
        }],
    ));
    lines.push(kv(
        "Security",
        vec![
            Span::styled(
                plural(problems, "problem"),
                Style::default()
                    .fg(if problems > 0 { Color::Red } else { GOOD })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · ", Style::default().fg(DIM)),
            Span::styled(
                plural(warnings, "warning"),
                Style::default()
                    .fg(if warnings > 0 { WARN } else { GOOD })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   (details after you pick a task)",
                Style::default().fg(DIM),
            ),
        ],
    ));
    lines
}

fn chip(text: &str, bg: Color) -> Span<'static> {
    Span::styled(
        format!(" {text} "),
        Style::default()
            .fg(Color::Black)
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    )
}

/// Verdict card: how many changes, and what the next step is.
pub fn verdict_lines(
    counts: [usize; 4],
    baseline_ready: bool,
    virtualized: bool,
) -> Vec<Line<'static>> {
    let [apply, already, unsupported, skipped] = counts;
    let mut lines = vec![
        Line::from(vec![
            chip(
                &format!("{apply} to apply"),
                if apply > 0 { GOOD } else { Color::Gray },
            ),
            Span::raw(" "),
            chip(&format!("{already} already set"), Color::Gray),
        ]),
        Line::from(vec![
            chip(
                &format!("{unsupported} unsupported"),
                if unsupported > 0 { WARN } else { Color::Gray },
            ),
            Span::raw(" "),
            chip(
                &format!("{skipped} skipped"),
                if skipped > 0 { Color::Red } else { Color::Gray },
            ),
        ]),
        Line::from(""),
    ];
    lines.push(Line::from(vec![
        Span::styled(
            if baseline_ready { glyph::ok() } else { "○" },
            Style::default().fg(if baseline_ready { GOOD } else { WARN }),
        ),
        Span::raw(if baseline_ready {
            " baseline measured"
        } else {
            " baseline not measured yet"
        }),
    ]));
    if virtualized {
        lines.push(Line::from(Span::styled(
            "  virtual machine: results here do not prove real speedups",
            Style::default().fg(DIM),
        )));
    }
    lines
}

/// Security audit card: problems first, each with its fix command when there is one.
pub fn security_lines(items: &[AuditItem]) -> Vec<Line<'static>> {
    let (problems, warnings) = counts_of(items);
    let passed = items.iter().filter(|i| i.severity == Severity::Ok).count();
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                plural(problems, "problem"),
                Style::default()
                    .fg(if problems > 0 { Color::Red } else { GOOD })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · ", Style::default().fg(DIM)),
            Span::styled(
                plural(warnings, "warning"),
                Style::default()
                    .fg(if warnings > 0 { WARN } else { GOOD })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · ", Style::default().fg(DIM)),
            Span::styled(format!("{passed} ok"), Style::default().fg(GOOD)),
        ]),
        Line::from(""),
    ];
    let mut shown: Vec<&AuditItem> = items
        .iter()
        .filter(|i| i.severity >= Severity::Warn)
        .collect();
    shown.sort_by_key(|i| std::cmp::Reverse(i.severity));
    for item in shown.iter().take(12) {
        let (label, bg) = if item.severity == Severity::Problem {
            ("PROBLEM", Color::Red)
        } else {
            ("WARNING", WARN)
        };
        lines.push(Line::from(vec![
            chip(label, bg),
            Span::styled(
                format!(" {} ", item.area),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
        ]));
        lines.push(Line::from(Span::raw(format!("   {}", item.text))));
        if let Some(fix) = item.fix {
            lines.push(Line::from(Span::styled(
                format!("   {} tw fix preview {fix}", glyph::ok()),
                Style::default().fg(ACCENT),
            )));
        }
        lines.push(Line::from(""));
    }
    if shown.is_empty() {
        lines.push(Line::from(Span::styled(
            "Nothing notable found.",
            Style::default().fg(GOOD),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "Fixes are made with `tw fix`, outside this wizard.",
            Style::default().fg(DIM),
        )));
    }
    lines
}

pub fn card<'a>(title: &str, lines: Vec<Line<'a>>) -> Paragraph<'a> {
    Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .block(panel(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_come_from_the_plan_headings() {
        let text = "Apply (2)\n  • a\nAlready configured (1)\nNot supported (0)\nDangerous — skipped (3)\n";
        assert_eq!(parse_counts(text), [2, 1, 0, 3]);
        assert_eq!(parse_counts("nothing"), [0, 0, 0, 0]);
    }

    #[test]
    fn security_card_lists_problems_before_warnings_and_shows_fixes() {
        let items = vec![
            AuditItem {
                area: "updates",
                severity: Severity::Warn,
                text: "old".into(),
                fix: None,
            },
            AuditItem {
                area: "ssh",
                severity: Severity::Problem,
                text: "root".into(),
                fix: Some("ssh-root-login-off"),
            },
            AuditItem {
                area: "ssh",
                severity: Severity::Ok,
                text: "fine".into(),
                fix: None,
            },
        ];
        let text: Vec<String> = security_lines(&items)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(
            text[0].contains("1 problems")
                && text[0].contains("1 warnings")
                && text[0].contains("1 ok")
        );
        let problem = text.iter().position(|l| l.contains("PROBLEM")).unwrap();
        let warning = text.iter().position(|l| l.contains("WARNING")).unwrap();
        assert!(problem < warning);
        assert!(
            text.iter()
                .any(|l| l.contains("tw fix preview ssh-root-login-off"))
        );
    }

    #[test]
    fn verdict_card_names_the_next_state() {
        let text = |l: Vec<Line>| {
            l.iter()
                .map(|x| {
                    x.spans
                        .iter()
                        .map(|s| s.content.as_ref())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(
            text(verdict_lines([1, 2, 0, 0], false, true)).contains("baseline not measured yet")
        );
        assert!(text(verdict_lines([1, 2, 0, 0], true, false)).contains("baseline measured"));
    }
}
