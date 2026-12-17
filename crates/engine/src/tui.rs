use crate::scan_host;
use crossterm::{
    event::{self, Event, KeyCode},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    widgets::{List, ListItem, Paragraph, Wrap},
};
use std::{
    io::{self, stdout},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use crate::tui_fixes::{Actions, FixScreen};
use crate::tui_jobs::{self, CheckData, Job, Kind, Output};
use crate::tui_tools::{Tool, ToolScreen};
use crate::tui_updates::{Actions as UpdateActions, UpdateScreen};

use crate::wizard::PURPOSES;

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
    let mut busy: Option<Job> = Some(tui_jobs::spawn_check());
    let mut check: Option<CheckData> = None;
    let mut plan_ctx: Option<[usize; 4]> = None;
    let mut has_baseline = false;
    let started = Instant::now();
    let mut popup: Option<(u8, Instant)> = None;
    let mut gauge = 0.0f64;
    let mut job_since: Option<Instant> = None;
    let mut view = 0usize;
    let mut help = false;
    let mut measured_after = false;
    let mut finished = false;
    let mut charts: Option<(crate::bench::ChartData, String, String)> = None;
    let options = crate::bench::Options::default();
    let warning = options.warning()?;
    let mut scroll = 0u16;
    let mut side_scroll = 0u16;
    // The panel the arrow keys move; Tab goes to the next one.
    let mut focus = 0usize;
    let mut upgrading: Option<UpdateScreen> = None;
    let mut tool: Option<ToolScreen> = None;
    // Saving the report samples the system for a few seconds.
    let mut saving: Option<mpsc::Receiver<String>> = None;
    let mut notice: Option<String> = None;
    // Updates are offered once, after the first check.
    let mut offer = false;
    let mut offered = std::env::var_os("TW_NO_UPDATE_OFFER").is_some();
    let mut fixing: Option<FixScreen> = None;
    loop {
        let tick = (started.elapsed().as_millis() / 80) as usize;
        if let Some(screen) = upgrading.as_mut() {
            screen.poll();
        }
        if let Some(screen) = tool.as_mut() {
            screen.poll();
        }
        if let Some(rx) = &saving
            && let Ok(text) = rx.try_recv()
        {
            saving = None;
            notice = Some(text);
        }
        let shown = if saving.is_some() {
            Some(60)
        } else if notice.is_some() {
            Some(61)
        } else if let Some(screen) = &tool {
            screen.popup_kind()
        } else if let Some(screen) = &upgrading {
            screen.popup_kind()
        } else if offer {
            Some(40)
        } else if let Some(screen) = &fixing {
            screen.popup_kind()
        } else if help {
            Some(1u8)
        } else if confirm_apply {
            Some(2)
        } else if confirm_reboot {
            Some(3)
        } else if confirm_measure {
            Some(4)
        } else {
            None
        };
        popup = shown.map(|kind| match popup {
            Some((was, since)) if was == kind => (kind, since),
            _ => (kind, Instant::now()),
        });
        let open = popup.map_or(0.0, |(_, since)| since.elapsed().as_secs_f64() / 0.18);
        match &busy {
            Some(job) => {
                if job_since != Some(job.started) {
                    job_since = Some(job.started);
                    gauge = 0.0;
                }
                gauge += (job.fraction() - gauge) * 0.2;
            }
            None => job_since = None,
        }
        let step_now = if let Some(job) = &busy {
            match job.kind {
                Kind::Check => 0,
                Kind::Plan => 1,
                Kind::Measure { after } => {
                    if after {
                        7
                    } else {
                        2
                    }
                }
            }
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
            if has_baseline { 3 } else { 2 }
        } else {
            1
        };
        terminal.draw(|frame| {
            use crate::tui_theme::{ACCENT, DIM, FRAME_W, GOOD, INK, WARN, banner, hanging, header, highlight, hints, modal, panel, scroll_panel, purpose_color, purpose_icon, purpose_info};
            use ratatui::text::{Line, Span};
            let areas = Layout::default().direction(Direction::Vertical).horizontal_margin(1)
                .constraints([Constraint::Length(5), Constraint::Min(5), Constraint::Length(1)])
                .split(frame.area());
            let (title_left, title_right) = crate::tui_theme::title_parts(&os);
            frame.render_widget(Paragraph::new(header(step_now, areas[0].width, tick))
                .block(crate::tui_theme::untitled().title(title_left).title_top(title_right)), areas[0]);
            let footer = |pairs: &[(&str, &str)]| Paragraph::new(hints(pairs));
            if let Some(job) = &busy {
                tui_jobs::render_job(frame, areas[1], job, tick, gauge);
                frame.render_widget(footer(&[("wait", "working; keys are ignored until it ends")]), areas[2]);
            } else if let Some(screen) = tool.as_mut() {
                screen.render(frame, areas[1], tick, open);
                frame.render_widget(footer(&[("↑/↓", "choose"), ("Tab", "window"), ("Enter", "act"), ("r", "reload"), ("Esc", "back")]), areas[2]);
            } else if let Some(screen) = upgrading.as_mut() {
                screen.render(frame, areas[1], tick, open);
                let keys: &[(&str, &str)] = if screen.running() { &[("wait", "apt is working")] } else if screen.installing() { &[("Space", "tick"), ("a", "category"), ("Enter", "install"), ("r", "refresh"), ("Tab", "window"), ("Esc", "back")] } else { &[("a", "all"), ("Space", "tick"), ("Enter", "ticked"), ("r", "refresh"), ("Tab", "window"), ("Esc", "skip")] };
                frame.render_widget(footer(keys), areas[2]);
            } else if let Some(screen) = fixing.as_mut() {
                screen.render(frame, areas[1], open);
                frame.render_widget(footer(&[("↑/↓", "choose"), ("Tab", "window"), ("Enter", "apply"), ("u", "undo"), ("Esc", "back")]), areas[2]);
            } else if let Some(text) = &result {
                let chart_view = charts.as_ref().filter(|(_, shown_for, _)| view != 3 && shown_for == text);
                if let Some((data, _, analysis)) = chart_view {
                    let title = ["Before / after", "Before / after", "Analysis", ""][view.min(3)];
                    let parts = |area: ratatui::layout::Rect| {
                        let show_change = data.has_after && !data.rows.is_empty();
                        let change_h = if show_change { (data.rows.len() as u16 + 7).min(area.height / 2) } else { 0 };
                        Layout::default().direction(Direction::Vertical)
                            .constraints([Constraint::Length(change_h), Constraint::Min(3)]).split(area)
                    };
                    let (left, right) = match view {
                        1 => (Some(areas[1]), None),
                        2 => (None, Some(areas[1])),
                        _ => {
                            let panes = Layout::default().direction(Direction::Horizontal)
                                .constraints([Constraint::Percentage(58), Constraint::Percentage(42)]).split(areas[1]);
                            (Some(panes[0]), Some(panes[1]))
                        }
                    };
                    let both = left.is_some() && right.is_some();
                    if let Some(area) = left {
                        let lines = hanging(crate::chart_view::lines_with(data, area.width.saturating_sub(FRAME_W), true), area.width.saturating_sub(FRAME_W));
                        scroll_panel(frame, area, title, lines, &mut scroll, !both || focus == 0);
                    }
                    if let Some(area) = right {
                        let parts = parts(area);
                        if parts[0].height > 0 {
                            frame.render_widget(Paragraph::new(crate::chart_view::change_lines(data, parts[0].width.saturating_sub(FRAME_W)))
                                .block(panel("Change by metric")), parts[0]);
                        }
                        let lines = highlight(analysis, parts[1].width.saturating_sub(FRAME_W));
                        let at = if both { &mut side_scroll } else { &mut scroll };
                        scroll_panel(frame, parts[1], "Analysis", lines, at, !both || focus == 1);
                    }
                } else if let (Some(counts), Some(chk), true) = (plan_ctx, check.as_ref(), text == &plan_preview) {
                    let rows = Layout::default().direction(Direction::Vertical)
                        .constraints([Constraint::Length(4), Constraint::Min(5)]).split(areas[1]);
                    let (next, color) = if has_baseline {
                        ("Baseline saved. Review the plan, then press a to apply. You confirm once more before anything changes.", GOOD)
                    } else {
                        ("Step 3: press m, then M, to measure the baseline. The plan below is only a preview; nothing is applied.", WARN)
                    };
                    frame.render_widget(Paragraph::new(Line::from(vec![Span::styled(format!(" {} ", crate::tui_theme::glyph::info()), Style::default().fg(color)), Span::raw(next)]))
                        .wrap(Wrap { trim: true }).block(banner("Next", color)), rows[0]);
                    let cols = Layout::default().direction(Direction::Horizontal)
                        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)]).split(rows[1]);
                    let lines = highlight(text, cols[0].width.saturating_sub(FRAME_W));
                    scroll_panel(frame, cols[0], "Plan details", lines, &mut scroll, focus == 0);
                    let side = Layout::default().direction(Direction::Vertical)
                        .constraints([Constraint::Length(8), Constraint::Min(5)]).split(cols[1]);
                    frame.render_widget(tui_jobs::card("Verdict", tui_jobs::verdict_lines(counts, has_baseline, chk.host.virtualization.is_some()), side[0].width), side[0]);
                    let lines = hanging(tui_jobs::security_lines(&chk.audit), side[1].width.saturating_sub(FRAME_W));
                    scroll_panel(frame, side[1], "Security audit", lines, &mut side_scroll, focus == 1);
                } else {
                    let lines = highlight(text, areas[1].width.saturating_sub(FRAME_W));
                    scroll_panel(frame, areas[1], "Result", lines, &mut scroll, true);
                }
                let bar = if applied_id.is_some() {
                    if needs_ssh_confirm {
                        footer(&[("m", "measure after"), ("c", "confirm SSH"), ("r", "roll back"), ("↑/↓", "scroll"), ("q", "quit")])
                    } else {
                        footer(&[("m", "measure after"), ("k", "keep"), ("r", "roll back"), ("Tab", "window"), ("v", "view"), ("↑/↓", "scroll"), ("?", "help"), ("q", "quit")])
                    }
                } else {
                    footer(&[("m", "measure"), ("a", "apply"), ("f", "fix"), ("U", "updates"), ("Tab", "window"), ("p", "back"), ("?", "help"), ("q", "quit")])
                };
                frame.render_widget(bar, areas[2]);
            } else {
                let panes = Layout::default().direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Length((areas[1].width * 38 / 100).max(44)),
                        Constraint::Min(30),
                    ]).split(areas[1]);
                let items: Vec<_> = PURPOSES.iter().map(|(title, id)| {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!("{}  ", purpose_icon(id)), Style::default().fg(purpose_color(id))),
                        Span::raw(*title),
                    ]))
                }).collect();
                let list = List::new(items)
                    .highlight_style(Style::default().fg(INK).bg(ACCENT).add_modifier(Modifier::BOLD))
                    .highlight_symbol("▌ ").block(panel("What is the server for?").border_style(Style::default().fg(if focus == 0 { ACCENT } else { crate::tui_theme::TRACK })));
                let mut state = ratatui::widgets::ListState::default(); state.select(Some(selected));
                let left = Layout::default().direction(Direction::Vertical)
                    .constraints([Constraint::Length(PURPOSES.len() as u16 + 3), Constraint::Min(6)]).split(panes[0]);
                frame.render_stateful_widget(list, left[0], &mut state);
                if let Some(chk) = &check {
                    let mut card = tui_jobs::server_card(chk);
                    let waiting = chk.updates.len();
                    if waiting > 0 {
                        card.push(Line::from(vec![Span::styled("Updates   ", Style::default().fg(DIM)), Span::styled(format!("{waiting} waiting, press U"), Style::default().fg(WARN))]));
                    }
                    let card = hanging(card, left[1].width.saturating_sub(FRAME_W));
                    scroll_panel(frame, left[1], "This server", card, &mut side_scroll, focus == 1);
                }
                let (id_title, id) = PURPOSES[selected];
                let (about, changes) = purpose_info(id);
                let mut info = vec![
                    Line::from(vec![Span::styled(format!("{}  ", purpose_icon(id)), Style::default().fg(purpose_color(id))), Span::styled(id_title, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))]),
                    Line::from(about),
                    Line::from(""),
                    Line::from(Span::styled("What HostTuner looks at", Style::default().add_modifier(Modifier::BOLD))),
                ];
                for c in changes { info.push(Line::from(vec![Span::styled("  • ", Style::default().fg(DIM)), Span::raw(c)])); }
                info.push(Line::from(""));
                info.push(Line::from(Span::styled("How it works", Style::default().add_modifier(Modifier::BOLD))));
                for (i, flow) in crate::about::ABOUT.flow.iter().enumerate() {
                    if i > 0 { info.push(Line::from(Span::styled("  │", Style::default().fg(crate::tui_theme::TRACK)))); }
                    info.push(Line::from(vec![
                        Span::styled("  ● ", Style::default().fg(crate::tui_theme::gradient(i as f64 / 4.0))),
                        Span::raw(format!("{:<18}", flow.step.en)),
                        Span::styled(flow.note.en.as_str(), Style::default().fg(DIM)),
                    ]));
                }
                info.push(Line::from(""));
                info.push(Line::from(Span::styled(crate::about::ABOUT.safety.en.as_str(), Style::default().fg(GOOD))));
                {
                    if let Some(warning) = crate::about::ABOUT.purposes.iter().find(|p| p.id == *id).and_then(|p| p.warning.as_ref()) {
                        info.push(Line::from(Span::styled(warning.en.as_str(), Style::default().fg(WARN))));
                    }
                }
                let info = hanging(info, panes[1].width.saturating_sub(FRAME_W));
                scroll_panel(frame, panes[1], "About this choice", info, &mut scroll, focus == 2);
                frame.render_widget(footer(&[("↑/↓", "choose"), ("Enter", "plan"), ("Tab", "window"), ("f", "fix"), ("U", "updates"), ("P", "programs"), ("H", "history"), ("D", "diagnose"), ("C", "clean"), ("T", "folders"), ("?", "help"), ("q", "quit")]), areas[2]);
            }
            if saving.is_some() {
                let lines = vec![Line::from(crate::tui_theme::pulse_bar(48, tick)), Line::from(""), Line::from("Collecting the report. Nothing is changed.")];
                modal(frame, "Please wait", ACCENT, lines, &[("wait", "a few seconds")], 60, 0, open);
            } else if let Some(text) = &notice {
                let lines = text.lines().map(|l| Line::from(l.to_owned())).collect();
                modal(frame, "Report", GOOD, lines, &[("any key", "close")], 78, 0, open);
            } else if help {
                let rows = [
                    ("↑ / ↓", "choose or scroll"),
                    ("Tab", "next window (also ← / →)"),
                    ("U", "package updates"),
                    ("P", "install programs"),
                    ("H / D / S", "history, diagnosis, services"),
                    ("C / T / L", "cleanup, folder tree, large logs"),
                    ("B / V", "CIS check, updates by CVE"),
                    ("X / K", "what has failed, backups"),
                    ("N", "people: switch off, sudo"),
                    ("F", "files: browse, move, delete"),
                    ("R", "schedule: timers and cron jobs"),
                    ("w", "save the report as HTML"),
                    ("f", "fix the problems that were found"),
                    ("Enter", "prepare the plan for the chosen task"),
                    ("m, then M", "measure (needs capital M to start)"),
                    ("a, then !", "review the plan and apply"),
                    ("v", "cycle: charts and analysis / report views"),
                    ("c", "confirm SSH access after network changes"),
                    ("k", "keep the changes"),
                    ("r", "roll back to the original values"),
                    ("i", "switch icons (Nerd Font / plain)"),
                    ("p", "pick another task"),
                    ("q", "quit; nothing is applied by quitting"),
                ];
                let lines: Vec<Line> = rows.iter().map(|(k, v)| Line::from(vec![
                    Span::styled(format!("{k:<11}"), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                    Span::raw(*v),
                ])).collect();
                modal(frame, "Keys", ACCENT, lines, &[("any key", "close")], 68, 0, open);
            } else if offer && let Some(chk) = &check {
                let security = chk.updates.iter().filter(|p| p.security).count();
                let lines = vec![
                    Line::from(Span::styled(format!("{} package update(s) are waiting, {security} of them for security.", chk.updates.len()), Style::default().add_modifier(Modifier::BOLD))),
                    Line::from(""),
                    Line::from("You can upgrade everything, pick single packages, or skip. Nothing changes until you confirm."),
                ];
                modal(frame, "Updates available", ACCENT, lines, &[("a", "all"), ("c", "choose"), ("Esc", "skip")], 68, 0, open);
            } else if confirm_measure {
                let lines = vec![
                    Line::from(warning.clone()),
                    Line::from(""),
                    Line::from(Span::styled("The test creates real load. Do this only when the server can take it.", Style::default().fg(WARN))),
                ];
                modal(frame, "Start the measurement?", WARN, lines, &[("M", "start"), ("any other key", "cancel")], 68, 0, open);
            } else if confirm_reboot {
                let lines = vec![
                    Line::from("The plan needs a manual reboot. The program will not reboot the server itself."),
                    Line::from(""),
                    Line::from(Span::styled("Give separate consent to apply these settings?", Style::default().add_modifier(Modifier::BOLD))),
                ];
                modal(frame, "Reboot settings", WARN, lines, &[("R", "consent"), ("any other key", "cancel")], 68, 0, open);
            } else if confirm_apply {
                let width = frame.area().width.saturating_sub(12).min(92);
                let mut lines = highlight(&plan_preview, width);
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled("Changes can be undone with `ht rollback ID`. Network changes get an auto-rollback timer.", Style::default().fg(GOOD))));
                modal(frame, "Review and confirm", WARN, lines, &[("!", "apply"), ("↑/↓", "scroll"), ("Esc", "cancel")], 100, scroll, open);
            }
        })?;
        if let Some(job) = &busy {
            let kind = job.kind;
            let outcome = match job.rx.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(match kind {
                    Kind::Measure { .. } => Output::Measure(Err(anyhow::anyhow!(
                        "the measurement stopped unexpectedly"
                    ))),
                    Kind::Plan => Output::Plan(Box::new(Err(anyhow::anyhow!(
                        "preparing the plan stopped unexpectedly"
                    )))),
                    Kind::Check => Output::Check(Box::new(CheckData {
                        host: scan_host(),
                        audit: Vec::new(),
                        updates: Vec::new(),
                    })),
                }),
            };
            if let Some(outcome) = outcome {
                busy = None;
                match outcome {
                    Output::Check(data) => {
                        offer = !offered && !data.updates.is_empty() && result.is_none();
                        offered = true;
                        check = Some(*data);
                    }
                    Output::Plan(res) => match *res {
                        Ok(d) => {
                            planned = d.plan;
                            plan_preview = d.preview.clone();
                            result = Some(d.preview);
                            plan_ctx = Some(d.counts);
                            has_baseline = d.baseline_ready;
                        }
                        Err(error) => {
                            profile_id = None;
                            result = Some(format!(
                                "Could not prepare the plan: {error:#}\nPress p to go back."
                            ));
                            plan_ctx = None;
                        }
                    },
                    Output::Measure(Ok(text)) => {
                        let after = matches!(kind, Kind::Measure { after: true });
                        if after {
                            measured_after = true;
                        } else {
                            has_baseline = true;
                        }
                        let shown =
                            format!("{text}\nPress r to roll back or k to keep the changes.");
                        charts = chart_screen(after, &shown);
                        view = 0;
                        result = Some(shown);
                    }
                    Output::Measure(Err(error)) => {
                        result = Some(format!("Measurement failed: {error:#}"))
                    }
                }
                scroll = 0;
                side_scroll = 0;
                focus = 0;
                continue;
            }
        }
        if !event::poll(Duration::from_millis(40))? {
            continue;
        }
        if let Event::Key(key) = event::read()? {
            if busy.is_some() {
                continue;
            }
            if saving.is_some() {
                continue;
            }
            if notice.is_some() {
                notice = None;
                continue;
            }
            if let Some(screen) = tool.as_mut() {
                if !screen.key(key.code) {
                    tool = None;
                }
                continue;
            }
            if let Some(screen) = upgrading.as_mut() {
                if !screen.key(key.code) {
                    if screen.changed() {
                        busy = Some(tui_jobs::spawn_check());
                    }
                    upgrading = None;
                }
                continue;
            }
            if offer {
                let choice = key.code;
                if matches!(choice, KeyCode::Char('a' | 'c' | 'U') | KeyCode::Enter)
                    && let Some(chk) = &check
                {
                    let mut screen = UpdateScreen::new(chk.updates.clone(), UpdateActions::real());
                    if choice == KeyCode::Char('a') {
                        screen.propose(true);
                    }
                    upgrading = Some(screen);
                }
                offer = false;
                continue;
            }
            if let Some(screen) = fixing.as_mut() {
                if !screen.key(key.code) {
                    // Show the state after the fixes, not before them.
                    if screen.changed() {
                        busy = Some(tui_jobs::spawn_check());
                    }
                    fixing = None;
                }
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
                    busy = Some(tui_jobs::spawn_measure(
                        applied_id.is_some(),
                        options.clone(),
                    ));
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
                                    "Settings are applied temporarily; the result is not yet confirmed by a measurement. Check SSH and press c within 2 minutes. If the measurement fails, run sudo ht rollback {tx}. Without SSH confirmation the timer restores the settings automatically."
                                )
                            } else {
                                format!(
                                    "Changes were made; their effect is not yet confirmed by a measurement. Press m to check. If the measurement fails or you do not like the result, run sudo ht rollback {tx}."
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
                KeyCode::Char('f') if !needs_ssh_confirm => {
                    if let Some(chk) = &check {
                        fixing = Some(FixScreen::new(&chk.audit, Actions::real()));
                    }
                }
                KeyCode::Char('H') if !needs_ssh_confirm => {
                    tool = Some(ToolScreen::new(Tool::History))
                }
                KeyCode::Char('D') => tool = Some(ToolScreen::new(Tool::Diagnose)),
                KeyCode::Char('S') if !needs_ssh_confirm => {
                    tool = Some(ToolScreen::new(Tool::Services))
                }
                KeyCode::Char(c @ ('C' | 'B' | 'V' | 'X' | 'L' | 'K' | 'T' | 'N' | 'F' | 'R'))
                    if !needs_ssh_confirm =>
                {
                    tool = Some(ToolScreen::new(match c {
                        'C' => Tool::Cleanup,
                        'B' => Tool::Baseline,
                        'V' => Tool::Cve,
                        'X' => Tool::Broken,
                        'L' => Tool::Logs,
                        'K' => Tool::Backups,
                        'N' => Tool::People,
                        'F' => Tool::Files,
                        'R' => Tool::Timers,
                        _ => Tool::Tree,
                    }))
                }
                KeyCode::Char('w') => {
                    let (tx, rx) = mpsc::channel();
                    let profile = profile_id.clone().unwrap_or_else(|| "common".into());
                    std::thread::spawn(move || {
                        let dir = std::env::current_dir().unwrap_or_else(|_| "/tmp".into());
                        let _ = tx.send(match crate::ops::save_report(&dir, &profile) {
                            Ok(path) => format!("Saved to\n{}", path.display()),
                            Err(e) => format!("Could not save the report:\n{e:#}"),
                        });
                    });
                    saving = Some(rx);
                }
                KeyCode::Char('P') if !needs_ssh_confirm => {
                    upgrading = Some(UpdateScreen::software(UpdateActions::real()));
                }
                KeyCode::Char('U') if !needs_ssh_confirm => {
                    if let Some(chk) = &check {
                        upgrading = Some(UpdateScreen::new(
                            chk.updates.clone(),
                            UpdateActions::real(),
                        ));
                    }
                }
                KeyCode::Tab | KeyCode::Right => {
                    focus = (focus + 1) % if result.is_none() { 3 } else { 2 };
                }
                KeyCode::BackTab | KeyCode::Left => {
                    let count = if result.is_none() { 3 } else { 2 };
                    focus = (focus + count - 1) % count;
                }
                KeyCode::Up if result.is_some() && focus == 1 => {
                    side_scroll = side_scroll.saturating_sub(1)
                }
                KeyCode::Down if result.is_some() && focus == 1 => {
                    side_scroll = side_scroll.saturating_add(1)
                }
                KeyCode::Up if result.is_some() => scroll = scroll.saturating_sub(1),
                KeyCode::Down if result.is_some() => scroll = scroll.saturating_add(1),
                KeyCode::Up if focus == 1 => side_scroll = side_scroll.saturating_sub(1),
                KeyCode::Down if focus == 1 => side_scroll = side_scroll.saturating_add(1),
                KeyCode::Up if focus == 2 => scroll = scroll.saturating_sub(1),
                KeyCode::Down if focus == 2 => scroll = scroll.saturating_add(1),
                KeyCode::Up => {
                    selected = selected.saturating_sub(1);
                    scroll = 0;
                }
                KeyCode::Down => {
                    selected = (selected + 1).min(PURPOSES.len() - 1);
                    scroll = 0;
                }
                KeyCode::Char('p') if result.is_some() && applied_id.is_none() => {
                    result = None;
                    plan_ctx = None;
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
                    if let Some(chk) = &check {
                        let id = PURPOSES[selected].1;
                        profile_id = Some(id.into());
                        applied_id = None;
                        needs_ssh_confirm = false;
                        busy = Some(tui_jobs::spawn_plan(id.into(), chk.host.clone()));
                        scroll = 0;
                    }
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
                                    "SSH confirmed. The timer was cancelled. Manual rollback: sudo ht rollback {id}. Press m to measure after the changes."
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
                KeyCode::Char('v') if charts.is_some() => view = (view + 1) % 4,
                KeyCode::Char('k') if applied_id.is_some() && !needs_ssh_confirm => {
                    if let Some(id) = applied_id.as_deref() {
                        finished = true;
                        result = Some(format!(
                            "Changes kept. Roll back at any time: sudo ht rollback {id}"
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

/// Plan and preview text for a profile, used to re-check the plan right before applying.
fn current_plan(id: &str) -> anyhow::Result<(Vec<crate::Recommendation>, String)> {
    let host = scan_host();
    let profile = wizard_profile(id)?;
    let plan = crate::build_plan(&profile, &host);
    let mut preview = crate::report::render_profile(&profile, &host, &plan);
    preview.push_str(&crate::wizard::glossary_for(&preview));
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
            "A detected client is on mainnet or its network is not stated. The wizard only changes testnet hosts. Use `sudo ht run --profile ethereum-node --network mainnet` for the extra warnings"
        );
    }
    let plan = crate::build_plan(&profile, &host);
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

pub(crate) fn ensure_root() -> anyhow::Result<()> {
    #[cfg(unix)]
    anyhow::ensure!(
        unsafe { libc::geteuid() } == 0,
        "To measure and apply, run the wizard through sudo ht"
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
