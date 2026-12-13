use crate::{build_plan, report, scan_host};
use crossterm::{
    event::{self, Event, KeyCode},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    widgets::{List, ListItem, Paragraph, Wrap},
};
use std::{
    io::{self, stdout},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Job {
    rx: mpsc::Receiver<anyhow::Result<String>>,
    after: bool,
    started: Instant,
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

use crate::wizard::{PURPOSES, glossary_for};

struct TerminalGuard;
impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen)?;
        Ok(Self)
    }
}
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(stdout(), LeaveAlternateScreen);
    }
}

pub fn run() -> anyhow::Result<()> {
    crate::tui_theme::init_icons();
    let os = os_name();
    let _guard = TerminalGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    let mut selected = 0usize;
    let mut profile_id: Option<String> = None;
    let mut result: Option<String> = None;
    let mut planned: Vec<crate::Recommendation> = Vec::new();
    let mut plan_preview = String::new();
    let mut applied_id: Option<String> = None;
    let mut needs_ssh_confirm = false;
    let mut confirm_apply = false;
    let mut confirm_reboot = false;
    let mut confirm_measure = false;
    let mut measuring: Option<Job> = None;
    let mut tick = 0usize;
    let mut view = 0usize;
    let mut help = false;
    let mut measured_after = false;
    let mut finished = false;
    let mut charts: Option<(crate::bench::ChartData, String, String)> = None;
    let options = crate::bench::Options::default();
    let warning = options.warning()?;
    let mut scroll = 0u16;
    loop {
        let step_now = if measuring.is_some() {
            if applied_id.is_some() { 7 } else { 2 }
        } else if finished {
            8
        } else if confirm_apply || confirm_reboot {
            4
        } else if confirm_measure {
            if applied_id.is_some() { 7 } else { 2 }
        } else if needs_ssh_confirm {
            6
        } else if measured_after {
            8
        } else if applied_id.is_some() {
            7
        } else if result.is_some() {
            3
        } else {
            1
        };
        terminal.draw(|frame| {
            use crate::tui_theme::{ACCENT, DIM, GOOD, WARN, alert, header, highlight, hints, panel, purpose_color, purpose_icon, purpose_info};
            use ratatui::text::{Line, Span};
            let areas = Layout::default().direction(Direction::Vertical)
                .constraints([Constraint::Length(4), Constraint::Min(5), Constraint::Length(1)])
                .split(frame.area());
            let (title_left, title_right) = crate::tui_theme::title_parts(&os);
            frame.render_widget(Paragraph::new(header(step_now, areas[0].width, tick))
                .block(crate::tui_theme::untitled().title(title_left).title_top(title_right)), areas[0]);
            let footer = |pairs: &[(&str, &str)]| Paragraph::new(hints(pairs));
            if let Some(job) = &measuring {
                let secs = job.started.elapsed().as_secs();
                let width = areas[1].width.saturating_sub(8) as usize;
                let comet = width.clamp(10, 60);
                let pos = tick % (comet * 2 - 2);
                let pos = if pos < comet { pos } else { comet * 2 - 2 - pos };
                let track: String = (0..comet).map(|i| if i == pos { '█' } else if i.abs_diff(pos) == 1 { '▓' } else if i.abs_diff(pos) == 2 { '▒' } else { '░' }).collect();
                let text = vec![
                    Line::from(""),
                    Line::from(vec![
                        Span::styled(format!("  {} ", SPINNER[tick % SPINNER.len()]), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                        Span::styled(if job.after { "Measuring after the change" } else { "Measuring the baseline" }, Style::default().add_modifier(Modifier::BOLD)),
                        Span::styled(format!("   {:02}:{:02}", secs / 60, secs % 60), Style::default().fg(WARN)),
                    ]),
                    Line::from(""),
                    Line::from(Span::styled(format!("  {track}"), Style::default().fg(ACCENT))),
                    Line::from(""),
                    Line::from("  The server is under test load. Five runs per test; this can take several minutes."),
                    Line::from(Span::styled("  Keys are ignored until it finishes. Nothing is changed by a measurement.", Style::default().fg(DIM))),
                ];
                frame.render_widget(Paragraph::new(text).block(alert("Measurement", WARN)), areas[1]);
                frame.render_widget(footer(&[("wait", "measurement in progress")]), areas[2]);
            } else if confirm_measure {
                frame.render_widget(Paragraph::new(format!("{warning}\n\nThe test creates real load. Do this only when the server can take it."))
                    .wrap(Wrap{trim:true}).block(alert("Start the measurement?", WARN)), areas[1]);
                frame.render_widget(footer(&[("M", "start"), ("any other key", "cancel")]), areas[2]);
            } else if confirm_reboot {
                frame.render_widget(Paragraph::new("The plan needs a manual reboot. The program will not reboot the server itself.\n\nGive separate consent to apply these settings?")
                    .wrap(Wrap{trim:true}).block(alert("Reboot settings", WARN)), areas[1]);
                frame.render_widget(footer(&[("R", "consent"), ("any other key", "cancel")]), areas[2]);
            } else if confirm_apply {
                let mut lines = highlight(&plan_preview);
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled("Changes can be undone with `tw rollback ID`. Network changes get an auto-rollback timer.", Style::default().fg(GOOD))));
                frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).scroll((scroll,0))
                    .block(alert("Review and confirm", WARN)), areas[1]);
                frame.render_widget(footer(&[("!", "apply"), ("↑/↓", "scroll"), ("Esc", "cancel")]), areas[2]);
            } else if let Some(text) = &result {
                let chart_view = charts.as_ref().filter(|(_, shown_for, _)| view != 3 && shown_for == text);
                if let Some((data, _, analysis)) = chart_view {
                    let title = ["Before / after", "Before / after", "Analysis", ""][view.min(3)];
                    let side = |frame: &mut ratatui::Frame, area: ratatui::layout::Rect| {
                        let show_change = data.has_after && !data.rows.is_empty();
                        let change_h = if show_change { (data.rows.len() as u16 + 5).min(area.height / 2) } else { 0 };
                        let parts = Layout::default().direction(Direction::Vertical)
                            .constraints([Constraint::Length(change_h), Constraint::Min(3)]).split(area);
                        if show_change {
                            frame.render_widget(Paragraph::new(crate::chart_view::change_lines(data, parts[0].width.saturating_sub(2)))
                                .block(panel("Change by metric")), parts[0]);
                        }
                        frame.render_widget(Paragraph::new(highlight(analysis)).wrap(Wrap { trim: false })
                            .scroll((scroll, 0)).block(panel("Analysis")), parts[1]);
                    };
                    let charts_widget = |width: u16| Paragraph::new(crate::chart_view::lines_with(data, width.saturating_sub(2), true))
                        .scroll((scroll, 0)).block(panel(title));
                    match view {
                        1 => frame.render_widget(charts_widget(areas[1].width), areas[1]),
                        2 => side(frame, areas[1]),
                        _ => {
                            let panes = Layout::default().direction(Direction::Horizontal)
                                .constraints([Constraint::Percentage(58), Constraint::Percentage(42)]).split(areas[1]);
                            frame.render_widget(charts_widget(panes[0].width), panes[0]);
                            side(frame, panes[1]);
                        }
                    }
                } else {
                    frame.render_widget(Paragraph::new(highlight(text)).wrap(Wrap { trim: false })
                        .scroll((scroll, 0)).block(panel("Check and plan")), areas[1]);
                }
                let bar = if applied_id.is_some() {
                    if needs_ssh_confirm {
                        footer(&[("m", "measure after"), ("c", "confirm SSH"), ("r", "roll back"), ("↑/↓", "scroll"), ("q", "quit")])
                    } else {
                        footer(&[("m", "measure after"), ("k", "keep"), ("r", "roll back"), ("Tab", "view"), ("↑/↓", "scroll"), ("?", "help"), ("q", "quit")])
                    }
                } else {
                    footer(&[("m", "measure baseline"), ("a", "review & apply"), ("Tab", "view"), ("p", "back"), ("↑/↓", "scroll"), ("?", "help"), ("q", "quit")])
                };
                frame.render_widget(bar, areas[2]);
            } else {
                let panes = Layout::default().direction(Direction::Horizontal)
                    .constraints([Constraint::Percentage(38), Constraint::Percentage(62)]).split(areas[1]);
                let items: Vec<_> = PURPOSES.iter().map(|(title, id)| {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!("{}  ", purpose_icon(id)), Style::default().fg(purpose_color(id))),
                        Span::raw(*title),
                    ]))
                }).collect();
                let list = List::new(items)
                    .highlight_style(Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD))
                    .highlight_symbol(" ▶ ").block(panel("What is the server for?"));
                let mut state = ratatui::widgets::ListState::default(); state.select(Some(selected));
                frame.render_stateful_widget(list, panes[0], &mut state);
                let (id_title, id) = PURPOSES[selected];
                let (about, changes) = purpose_info(id);
                let mut info = vec![
                    Line::from(vec![Span::styled(format!("{}  ", purpose_icon(id)), Style::default().fg(purpose_color(id))), Span::styled(id_title, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))]),
                    Line::from(about),
                    Line::from(""),
                    Line::from(Span::styled("What Tunewright looks at", Style::default().add_modifier(Modifier::BOLD))),
                ];
                for c in changes { info.push(Line::from(vec![Span::styled("  • ", Style::default().fg(DIM)), Span::raw(*c)])); }
                info.push(Line::from(""));
                info.push(Line::from(Span::styled("How it works", Style::default().add_modifier(Modifier::BOLD))));
                for step in ["Check the server (read-only)", "Measure before", "Show a plan with risks", "Apply only after you confirm", "Measure after, then keep or roll back"] {
                    info.push(Line::from(vec![Span::styled("  › ", Style::default().fg(DIM)), Span::raw(step)]));
                }
                info.push(Line::from(""));
                info.push(Line::from(Span::styled("Every change can be rolled back. Nothing is applied without your confirmation.", Style::default().fg(GOOD))));
                if matches!(id, "blockchain") {
                    info.push(Line::from(Span::styled("Never reads validator keys. Never restarts clients.", Style::default().fg(WARN))));
                }
                frame.render_widget(Paragraph::new(info).wrap(Wrap { trim: true }).block(panel("About this choice")), panes[1]);
                frame.render_widget(footer(&[("↑/↓", "choose"), ("Enter", "check the server"), ("i", "icons"), ("?", "help"), ("q", "quit")]), areas[2]);
            }
            if help {
                use ratatui::widgets::Clear;
                let area = frame.area();
                let w = area.width.min(64);
                let h = area.height.min(17);
                let rect = ratatui::layout::Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
                let rows = [
                    ("↑ / ↓", "choose or scroll"),
                    ("Enter", "check the server for the chosen task"),
                    ("m, then M", "measure (needs capital M to start)"),
                    ("a, then !", "review the plan and apply"),
                    ("Tab", "cycle: charts + analysis / charts / analysis / report"),
                    ("c", "confirm SSH access after network changes"),
                    ("k", "keep the changes"),
                    ("r", "roll back to the original values"),
                    ("i", "switch icons (Nerd Font / plain)"),
                    ("p", "pick another task"),
                    ("q", "quit; nothing is applied by quitting"),
                ];
                let mut lines: Vec<Line> = rows.iter().map(|(k, v)| Line::from(vec![
                    Span::styled(format!(" {k:<10}"), Style::default().fg(Color::Black).bg(Color::Gray).add_modifier(Modifier::BOLD)),
                    Span::raw(format!("  {v}")),
                ])).collect();
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled("Press any key to close.", Style::default().fg(DIM))));
                frame.render_widget(Clear, rect);
                frame.render_widget(Paragraph::new(lines).block(alert("Keys", ACCENT)), rect);
            }
        })?;
        if let Some(job) = &measuring {
            let after = job.after;
            let outcome = match job.rx.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("the measurement stopped unexpectedly")))
                }
            };
            if let Some(outcome) = outcome {
                measuring = None;
                match outcome {
                    Ok(text) => {
                        if after {
                            measured_after = true;
                        }
                        let shown =
                            format!("{text}\nPress r to roll back or k to keep the changes.");
                        charts = chart_screen(after, &shown);
                        view = 0;
                        result = Some(shown);
                    }
                    Err(error) => result = Some(format!("Measurement failed: {error:#}")),
                }
                scroll = 0;
                continue;
            }
        }
        if !event::poll(Duration::from_millis(100))? {
            tick = tick.wrapping_add(1);
            continue;
        }
        if let Event::Key(key) = event::read()? {
            if measuring.is_some() {
                continue;
            }
            if help {
                help = false;
                continue;
            }
            if key.code == KeyCode::Char('?') {
                help = true;
                continue;
            }
            if confirm_measure {
                confirm_measure = false;
                if key.code == KeyCode::Char('M') {
                    let after = applied_id.is_some();
                    let (tx, rx) = mpsc::channel();
                    let job_options = options.clone();
                    thread::spawn(move || {
                        let _ = tx.send(ensure_root().and_then(|_| {
                            crate::bench::run_approved(Path::new("/"), &job_options, after)
                        }));
                    });
                    measuring = Some(Job {
                        rx,
                        after,
                        started: Instant::now(),
                    });
                }
                continue;
            }
            if confirm_apply || confirm_reboot {
                if confirm_apply && matches!(key.code, KeyCode::Up | KeyCode::Down) {
                    scroll = if key.code == KeyCode::Up {
                        scroll.saturating_sub(1)
                    } else {
                        scroll.saturating_add(1)
                    };
                    continue;
                }
                scroll = 0;
                let reboot = confirm_reboot;
                confirm_apply = false;
                confirm_reboot = false;
                if !reboot
                    && key.code == KeyCode::Char('!')
                    && planned.iter().any(|r| r.reboot_required)
                {
                    confirm_reboot = true;
                    continue;
                }
                if key.code == KeyCode::Char(if reboot { 'R' } else { '!' }) {
                    let Some(id) = profile_id.as_deref() else {
                        continue;
                    };
                    match apply_profile(id, &planned, reboot) {
                        Ok((tx, ssh)) => {
                            applied_id = Some(tx.clone());
                            needs_ssh_confirm = ssh;
                            result = Some(if ssh {
                                format!(
                                    "Settings are applied temporarily; the result is not yet confirmed by a measurement. Check SSH and press c within 2 minutes. If the measurement fails, run sudo tw rollback {tx}. Without SSH confirmation the timer restores the settings automatically."
                                )
                            } else {
                                format!(
                                    "Changes were made; their effect is not yet confirmed by a measurement. Press m to check. If the measurement fails or you do not like the result, run sudo tw rollback {tx}."
                                )
                            });
                            scroll = 0;
                        }
                        Err(error) => {
                            if let Ok((fresh_plan, fresh_preview)) = current_plan(id)
                                && fresh_plan != planned
                            {
                                planned = fresh_plan;
                                plan_preview = fresh_preview;
                                result = Some(format!(
                                    "The plan changed after the preview: {error:#}\nReview the updated plan and press a to confirm again."
                                ));
                                scroll = 0;
                                continue;
                            }
                            result = Some(format!(
                                "Could not apply: {error:#}\nCheck the messages above. To change the plan, press p."
                            ))
                        }
                    }
                }
                continue;
            }
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Char('i') => crate::tui_theme::toggle_icons(),
                KeyCode::Up if result.is_some() => scroll = scroll.saturating_sub(1),
                KeyCode::Down if result.is_some() => scroll = scroll.saturating_add(1),
                KeyCode::Up => selected = selected.saturating_sub(1),
                KeyCode::Down => selected = (selected + 1).min(PURPOSES.len() - 1),
                KeyCode::Char('p') if result.is_some() && applied_id.is_none() => {
                    result = None;
                    profile_id = None;
                    planned.clear();
                    plan_preview.clear();
                    applied_id = None;
                    needs_ssh_confirm = false;
                    measured_after = false;
                    finished = false;
                    scroll = 0;
                }
                KeyCode::Enter if result.is_none() => {
                    let id = PURPOSES[selected].1;
                    profile_id = Some(id.into());
                    applied_id = None;
                    needs_ssh_confirm = false;
                    let (plan, preview) = current_plan(id)?;
                    planned = plan;
                    plan_preview = preview.clone();
                    result = Some(preview);
                    scroll = 0;
                }
                KeyCode::Char('m') if result.is_some() => {
                    if needs_ssh_confirm {
                        result = Some(
                            "First check SSH access and press c. To roll back, press r.".into(),
                        );
                        scroll = 0;
                    } else {
                        confirm_measure = true;
                    }
                }
                KeyCode::Char('a') if result.is_some() && applied_id.is_none() => {
                    if planned.is_empty() {
                        result = Some(format!("There are no suitable changes.\n{plan_preview}"));
                    } else {
                        confirm_apply = true;
                    }
                    scroll = 0;
                }
                KeyCode::Char('c') if needs_ssh_confirm => {
                    if let Some(id) = applied_id.as_deref() {
                        match crate::apply::confirm(
                            Path::new("/"),
                            id,
                            &crate::network_guard::SystemdGuard,
                        ) {
                            Ok(_) => {
                                needs_ssh_confirm = false;
                                result = Some(format!(
                                    "SSH confirmed. The timer was cancelled. Manual rollback: sudo tw rollback {id}. Press m to measure after the changes."
                                ));
                            }
                            Err(error) => {
                                result = Some(format!(
                                    "Confirmation failed: {error:#}. The auto-rollback timer stays active."
                                ))
                            }
                        }
                    }
                }
                KeyCode::Tab if charts.is_some() => view = (view + 1) % 4,
                KeyCode::Char('v') if charts.is_some() => view = if view == 3 { 0 } else { 3 },
                KeyCode::Char('k') if applied_id.is_some() && !needs_ssh_confirm => {
                    if let Some(id) = applied_id.as_deref() {
                        finished = true;
                        result = Some(format!(
                            "Changes kept. Roll back at any time: sudo tw rollback {id}"
                        ));
                        scroll = 0;
                    }
                }
                KeyCode::Char('r') if applied_id.is_some() => {
                    if let Some(id) = applied_id.as_deref() {
                        match crate::apply::rollback(Path::new("/"), id) {
                            Ok(_) => {
                                result =
                                    Some(format!("Original values restored (transaction {id})."));
                                applied_id = None;
                                needs_ssh_confirm = false;
                                finished = true;
                            }
                            Err(error) => result = Some(format!("Rollback failed: {error:#}")),
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                l.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim_matches('"').to_owned())
            })
        })
        .unwrap_or_else(|| "Linux".into())
}

fn wizard_profile(id: &str) -> anyhow::Result<crate::Profile> {
    crate::wizard::load_profile(id)
}

fn current_plan(id: &str) -> anyhow::Result<(Vec<crate::Recommendation>, String)> {
    let host = scan_host();
    let profile = wizard_profile(id)?;
    let plan = build_plan(&profile, &host);
    let mut preview = report::render_profile(&profile, &host, &plan);
    if crate::wizard::is_node_profile(&profile.id) {
        let node = crate::node::scan_node();
        preview.push_str(&format!(
            "\n{}{}",
            crate::node::render(&node, false),
            crate::node::live_report(&node)
        ));
    }
    let items = crate::audit::audit(&host, &crate::audit::gather(Path::new("/")));
    let notable: Vec<_> = items
        .iter()
        .filter(|i| i.severity >= crate::audit::Severity::Warn)
        .collect();
    if !notable.is_empty() {
        preview.push_str(
            "\nSECURITY AUDIT (read-only; fixes are made with `tw fix`, outside this wizard)\n",
        );
        for item in notable.iter().take(10) {
            let tag = if item.severity == crate::audit::Severity::Problem {
                "PROBLEM"
            } else {
                "WARNING"
            };
            preview.push_str(&format!("  [{tag}] {}: {}\n", item.area, item.text));
        }
    }
    preview.push_str(&glossary_for(&preview));
    Ok((plan, preview))
}

fn apply_profile(
    id: &str,
    expected_plan: &[crate::Recommendation],
    reboot: bool,
) -> anyhow::Result<(String, bool)> {
    ensure_root()?;
    let host = scan_host();
    let baseline = crate::bench::load_baseline(Path::new("/"))?;
    anyhow::ensure!(
        crate::bench::matches_host(&baseline, &host),
        "First press m for a baseline measurement on this server"
    );
    let profile = wizard_profile(id)?;
    if crate::wizard::is_node_profile(&profile.id) {
        let node = crate::node::scan_node();
        anyhow::ensure!(
            node.clients
                .iter()
                .all(|c| c.network == crate::node::detect::NetworkClass::Testnet),
            "A detected client is on mainnet or its network is not stated. The wizard only changes testnet hosts. Use `sudo tw run --profile ethereum-node --network mainnet` for the extra warnings"
        );
    }
    let plan = build_plan(&profile, &host);
    anyhow::ensure!(
        plan == expected_plan,
        "the server state changed after the plan was shown"
    );
    anyhow::ensure!(
        !plan.is_empty(),
        "There are no suitable changes; nothing was changed"
    );
    let ssh = plan.iter().any(|item| item.key.starts_with("net."));
    let tx = crate::apply::apply_confirmed(
        Path::new("/"),
        &plan,
        true,
        reboot,
        &crate::network_guard::SystemdGuard,
    )?;
    Ok((tx, ssh))
}

fn ensure_root() -> anyhow::Result<()> {
    #[cfg(unix)]
    anyhow::ensure!(
        unsafe { libc::geteuid() } == 0,
        "To measure and apply, run the wizard through sudo tw"
    );
    Ok(())
}

/// Builds the chart view for the measurement that was just stored. Failure just means "text only".
fn chart_screen(after: bool, shown: &str) -> Option<(crate::bench::ChartData, String, String)> {
    let root = Path::new("/");
    let virtualized = scan_host().virtualization.is_some();
    let baseline = crate::bench::load_baseline(root).ok()?;
    if after {
        let (before, after) = crate::bench::load_pair(root).ok()?;
        let data = crate::bench::chart_data(&before, &after);
        let text = crate::bench::analysis(&before, Some(&after), &data, virtualized);
        Some((data, shown.to_string(), text))
    } else {
        let data = crate::bench::baseline_data(&baseline);
        let text = crate::bench::analysis(&baseline, None, &data, virtualized);
        Some((data, shown.to_string(), text))
    }
}
