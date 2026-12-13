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
    widgets::{Block, Borders, List, ListItem, Paragraph, Wrap},
};
use std::{
    io::{self, stdout},
    path::Path,
};

use crate::wizard::{PURPOSES, glossary_for, progress};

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
    let mut pending_measure: Option<bool> = None;
    let mut measured_after = false;
    let mut finished = false;
    let mut charts: Option<(crate::bench::ChartData, String, String)> = None;
    let mut charts_hidden = false;
    let options = crate::bench::Options::default();
    let warning = options.warning()?;
    let mut scroll = 0u16;
    loop {
        let step_now = if pending_measure.is_some() {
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
            let areas = Layout::default().direction(Direction::Vertical)
                .constraints([Constraint::Length(3), Constraint::Min(5), Constraint::Length(3)])
                .split(frame.area());
            frame.render_widget(Paragraph::new(progress(step_now).replace('\n', "  ·  "))
                .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
                .block(Block::default().borders(Borders::ALL).title("Tunewright · server tuning wizard")), areas[0]);
            if pending_measure.is_some() {
                frame.render_widget(Paragraph::new("Measuring. The server is under load now; the program just waits. Do not press keys.").wrap(Wrap{trim:true}).block(Block::default().borders(Borders::ALL).title("Measurement")), areas[1]);
            } else if confirm_measure {
                frame.render_widget(Paragraph::new(format!("{warning}\nPress M to start or any other key to cancel.")).wrap(Wrap{trim:true}),areas[1]);
            } else if confirm_reboot {
                frame.render_widget(Paragraph::new("The plan needs a manual reboot. The program will not reboot the server itself. Press R to give separate consent or any other key to cancel.").wrap(Wrap{trim:true}), areas[1]);
            } else if confirm_apply {
                frame.render_widget(Paragraph::new(format!("{}\n\nChanges can be undone with `tw rollback ID`. Network changes get an auto-rollback timer.\nPress ! to continue. Esc cancels the apply.", plan_preview))
                    .wrap(Wrap { trim: true }).scroll((scroll,0)).block(Block::default().borders(Borders::ALL).title("Confirm apply")), areas[1]);
                frame.render_widget(Paragraph::new("↑/↓ scroll · ! apply · Esc cancel"), areas[2]);
            } else if let Some(text) = &result {
                let chart_view = charts.as_ref().filter(|(_, shown_for, _)| !charts_hidden && shown_for == text);
                if let Some((data, _, analysis)) = chart_view {
                    let panes = Layout::default().direction(Direction::Horizontal)
                        .constraints([Constraint::Percentage(62), Constraint::Percentage(38)]).split(areas[1]);
                    frame.render_widget(Paragraph::new(crate::chart_view::lines(data, panes[0].width))
                        .scroll((scroll, 0)).block(Block::default().borders(Borders::ALL).title("Charts")), panes[0]);
                    frame.render_widget(Paragraph::new(analysis.as_str()).wrap(Wrap { trim: false })
                        .scroll((scroll, 0)).block(Block::default().borders(Borders::ALL).title("Analysis")), panes[1]);
                } else {
                    frame.render_widget(Paragraph::new(text.as_str()).wrap(Wrap { trim: false })
                        .scroll((scroll, 0)).block(Block::default().borders(Borders::ALL).title("Check and plan")), areas[1]);
                }
                let hint = if applied_id.is_some() {
                    if needs_ssh_confirm { "m measure after · c confirm SSH · r roll back · p other task · ↑/↓ scroll · q quit" }
                    else { "m measure after · k keep · r roll back · v charts/text · p other task · ↑/↓ scroll · q quit" }
                } else {
                    "m baseline measurement · a review and confirm · v charts/text · p back · ↑/↓ scroll · q quit"
                };
                frame.render_widget(Paragraph::new(hint).style(Style::default().fg(Color::Gray)), areas[2]);
            } else {
                let items: Vec<_> = PURPOSES.iter().map(|(title, _)| ListItem::new(*title)).collect();
                let list = List::new(items).highlight_style(Style::default().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD))
                    .highlight_symbol("› ").block(Block::default().borders(Borders::ALL).title("What is the server for?"));
                let mut state = ratatui::widgets::ListState::default(); state.select(Some(selected));
                frame.render_stateful_widget(list, areas[1], &mut state);
                frame.render_widget(Paragraph::new("↑/↓ choose · Enter check the server · q quit"), areas[2]);
            }
        })?;
        if let Some(after) = pending_measure.take() {
            let outcome = ensure_root()
                .and_then(|_| crate::bench::run_approved(Path::new("/"), &options, after));
            match outcome {
                Ok(text) => {
                    if after {
                        measured_after = true;
                    }
                    let shown = format!("{text}\nPress r to roll back or k to keep the changes.");
                    charts = chart_screen(after, &shown);
                    charts_hidden = false;
                    result = Some(shown);
                }
                Err(error) => result = Some(format!("Measurement failed: {error:#}")),
            }
            scroll = 0;
            continue;
        }
        if let Event::Key(key) = event::read()? {
            if confirm_measure {
                confirm_measure = false;
                if key.code == KeyCode::Char('M') {
                    pending_measure = Some(applied_id.is_some());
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
                KeyCode::Char('v') if charts.is_some() => charts_hidden = !charts_hidden,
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
