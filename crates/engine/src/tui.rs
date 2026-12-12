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
    text::Line,
    widgets::{Block, Borders, List, ListItem, Paragraph},
};
use std::io::{self, stdout};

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
    let mut result: Option<String> = None;
    loop {
        terminal.draw(|frame| {
            let areas = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Min(5),
                    Constraint::Length(2),
                ])
                .split(frame.area());
            let header = Paragraph::new("Tunewright · безопасная настройка Linux-сервера")
                .style(
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )
                .block(Block::default().borders(Borders::ALL).title("Мастер"));
            frame.render_widget(header, areas[0]);
            if let Some(text) = &result {
                frame.render_widget(
                    Paragraph::new(text.as_str()).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title("Сканирование и план"),
                    ),
                    areas[1],
                );
            } else {
                let items: Vec<_> = PURPOSES
                    .iter()
                    .map(|(title, _)| ListItem::new(*title))
                    .collect();
                let list = List::new(items)
                    .highlight_style(
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    )
                    .highlight_symbol("› ")
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title("Для чего сервер?"),
                    );
                let mut state = ratatui::widgets::ListState::default();
                state.select(Some(selected));
                frame.render_stateful_widget(list, areas[1], &mut state);
            }
            let hint = if result.is_some() {
                "↑/↓ выбор · Enter повторить · p назад · q выход"
            } else {
                "↑/↓ выбор · Enter продолжить · q выход"
            };
            frame.render_widget(
                Paragraph::new(Line::from(hint)).style(Style::default().fg(Color::Gray)),
                areas[2],
            );
        })?;
        if let Event::Key(key) = event::read()? {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Char('p') if result.is_some() => result = None,
                KeyCode::Up => selected = selected.saturating_sub(1),
                KeyCode::Down => selected = (selected + 1).min(PURPOSES.len() - 1),
                KeyCode::Enter => {
                    let id = PURPOSES[selected].1;
                    let host = scan_host();
                    let profile = profiles::builtin(id)?;
                    let plan = build_plan(&profile, &host);
                    result = Some(report::render_profile(&profile, &host, &plan));
                }
                _ => {}
            }
        }
    }
    Ok(())
}
