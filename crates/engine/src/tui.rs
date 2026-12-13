use crate::{build_plan, profiles, report, scan_host};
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

const PURPOSES: [(&str, &str); 6] = [
    ("Веб-сайт", "web"),
    ("База данных", "database"),
    ("Блокчейн-нода", "blockchain"),
    ("Малая задержка", "low-latency"),
    ("Файловое хранилище", "files"),
    ("Не знаю", "common"),
];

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
    let mut scroll = 0u16;
    loop {
        terminal.draw(|frame| {
            let areas = Layout::default().direction(Direction::Vertical)
                .constraints([Constraint::Length(3), Constraint::Min(5), Constraint::Length(3)])
                .split(frame.area());
            frame.render_widget(Paragraph::new("Tunewright · мастер настройки сервера")
                .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
                .block(Block::default().borders(Borders::ALL).title("Шаги: задача → проверка → замер → подтверждение → откат")), areas[0]);
            if confirm_reboot {
                frame.render_widget(Paragraph::new("План требует ручной перезагрузки. Программа сама сервер не перезагрузит. Нажмите R для отдельного согласия или любую другую клавишу для отмены.").wrap(Wrap{trim:true}), areas[1]);
            } else if confirm_apply {
                frame.render_widget(Paragraph::new(format!("{}\n\nИзменения обратимы командой `tw rollback ID`. Сетевые изменения получат таймер автоотката.\nЧтобы продолжить, нажмите !. Esc отменяет применение.", plan_preview))
                    .wrap(Wrap { trim: true }).scroll((scroll,0)).block(Block::default().borders(Borders::ALL).title("Подтвердите применение")), areas[1]);
                frame.render_widget(Paragraph::new("↑/↓ прокрутка · ! применить · Esc отменить"), areas[2]);
            } else if let Some(text) = &result {
                frame.render_widget(Paragraph::new(text.as_str()).wrap(Wrap { trim: false })
                    .scroll((scroll, 0)).block(Block::default().borders(Borders::ALL).title("Проверка и план")), areas[1]);
                let hint = if applied_id.is_some() {
                    if needs_ssh_confirm { "m замер после · c подтвердить SSH · r откатить · p другая задача · ↑/↓ прокрутка · q выход" }
                    else { "m замер после · r откатить · p другая задача · ↑/↓ прокрутка · q выход" }
                } else {
                    "m базовый замер · a посмотреть подтверждение · p назад · ↑/↓ прокрутка · q выход"
                };
                frame.render_widget(Paragraph::new(hint).style(Style::default().fg(Color::Gray)), areas[2]);
            } else {
                let items: Vec<_> = PURPOSES.iter().map(|(title, _)| ListItem::new(*title)).collect();
                let list = List::new(items).highlight_style(Style::default().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD))
                    .highlight_symbol("› ").block(Block::default().borders(Borders::ALL).title("Для чего сервер?"));
                let mut state = ratatui::widgets::ListState::default(); state.select(Some(selected));
                frame.render_stateful_widget(list, areas[1], &mut state);
                frame.render_widget(Paragraph::new("↑/↓ выбор · Enter проверить сервер · q выход"), areas[2]);
            }
        })?;
        if let Event::Key(key) = event::read()? {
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
                                    "Настройки временно применены; результат ещё не подтверждён замером. Проверьте SSH и нажмите c в течение 2 минут. Если замер завершится ошибкой, выполните sudo tw rollback {tx}. Без подтверждения SSH таймер вернёт настройки автоматически."
                                )
                            } else {
                                format!(
                                    "Изменения внесены; их эффект ещё не подтверждён замером. Нажмите m для проверки. Если замер завершится ошибкой или результат вас не устроит, выполните sudo tw rollback {tx}."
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
                                    "План изменился после предварительного просмотра: {error:#}\nПроверьте обновлённый план и нажмите a для нового подтверждения."
                                ));
                                scroll = 0;
                                continue;
                            }
                            result = Some(format!(
                                "Не удалось применить: {error:#}\nПроверьте сообщения выше. Чтобы изменить план, нажмите p."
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
                    let after = applied_id.is_some();
                    match benchmark(after) {
                        Ok(text) => result = Some(text),
                        Err(error) => result = Some(format!("Замер не выполнен: {error:#}")),
                    }
                    scroll = 0;
                }
                KeyCode::Char('a') if result.is_some() && applied_id.is_none() => {
                    if planned.is_empty() {
                        result = Some(format!("Подходящих изменений нет.\n{plan_preview}"));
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
                                    "SSH подтверждён. Таймер отменён. Откат вручную: sudo tw rollback {id}. Нажмите m для замера после изменений."
                                ));
                            }
                            Err(error) => {
                                result = Some(format!(
                                    "Подтверждение не удалось: {error:#}. Таймер автоотката оставлен активным."
                                ))
                            }
                        }
                    }
                }
                KeyCode::Char('r') if applied_id.is_some() => {
                    if let Some(id) = applied_id.as_deref() {
                        match crate::apply::rollback(Path::new("/"), id) {
                            Ok(_) => {
                                result = Some(format!(
                                    "Исходные значения восстановлены (транзакция {id})."
                                ));
                                applied_id = None;
                                needs_ssh_confirm = false;
                            }
                            Err(error) => result = Some(format!("Откат не выполнен: {error:#}")),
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
    if id == "common" {
        return profiles::builtin(id);
    }
    profiles::load(id, &["/etc/tunewright/profiles".into()])
}

fn current_plan(id: &str) -> anyhow::Result<(Vec<crate::Recommendation>, String)> {
    let host = scan_host();
    let profile = wizard_profile(id)?;
    let plan = build_plan(&profile, &host);
    let preview = report::render_profile(&profile, &host, &plan);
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
        "Сначала нажмите m для базового замера на этом сервере"
    );
    let profile = wizard_profile(id)?;
    let plan = build_plan(&profile, &host);
    anyhow::ensure!(
        plan == expected_plan,
        "состояние сервера изменилось после просмотра плана"
    );
    anyhow::ensure!(
        !plan.is_empty(),
        "Подходящих изменений нет; ничего не менялось"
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

fn benchmark(after: bool) -> anyhow::Result<String> {
    ensure_root()?;
    let host = scan_host();
    let mut measurement = crate::bench::measure(&host);
    measurement.tools = crate::bench::run_optional_tools(None, false);
    let root = Path::new("/");
    if after {
        let before = crate::bench::load_baseline(root)?;
        anyhow::ensure!(
            crate::bench::matches_host(&before, &host),
            "Сервер или ядро изменилось; базовый замер больше несопоставим"
        );
        std::fs::create_dir_all("/var/lib/tunewright/benchmarks")?;
        std::fs::write(
            "/var/lib/tunewright/benchmarks/after.json",
            serde_json::to_vec_pretty(&measurement)?,
        )?;
        Ok(crate::bench::render_comparison(&before, &measurement))
    } else {
        crate::bench::store_baseline(root, &measurement)?;
        let tools = measurement
            .tools
            .iter()
            .map(|s| format!("{}: {}", s.tool, s.result))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(format!(
            "Базовый замер сохранён. Теперь нажмите a, чтобы посмотреть план и подтвердить применение.\n{}",
            tools
        ))
    }
}

fn ensure_root() -> anyhow::Result<()> {
    #[cfg(unix)]
    anyhow::ensure!(
        unsafe { libc::geteuid() } == 0,
        "Для замеров и применения запустите мастер через sudo tw"
    );
    Ok(())
}
