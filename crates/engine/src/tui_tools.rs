//! History, diagnosis and service restarts: a list on the left, details on the right, and a
//! typed word before anything changes.
use crate::{
    ops::{self, Change},
    tui_theme::{
        ACCENT, DIM, FRAME_W, GOOD, INK, MUTED, TRACK, WARN, hanging, highlight, modal, panel,
        pulse_bar, scroll_panel,
    },
};
use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{List, ListItem, ListState},
};
use std::{path::Path, sync::mpsc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    History,
    Diagnose,
    Services,
}

struct Item {
    label: String,
    detail: String,
    /// Word to type and the question, when Enter can do something.
    action: Option<(&'static str, String)>,
}

enum Stage {
    Browse,
    Loading(mpsc::Receiver<Vec<Item>>),
    Consent { input: String },
    Message { title: &'static str, text: String },
}

pub struct ToolScreen {
    tool: Tool,
    items: Vec<Item>,
    changes: Vec<Change>,
    selected: usize,
    scroll: u16,
    right_focus: bool,
    stage: Stage,
}

/// Seconds since the epoch as `YYYY-MM-DD HH:MM` UTC (civil-from-days).
pub fn utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        seconds % 86_400 / 3600,
        seconds % 3600 / 60
    )
}

fn history_items(changes: &[Change]) -> Vec<Item> {
    changes
        .iter()
        .enumerate()
        .map(|(at, c)| Item {
            label: format!("{}  {}", utc(c.unix_time), c.what.join(", ")),
            detail: format!(
                "When: {} UTC\nState: {}\nChanged: {}\n\n{}",
                utc(c.unix_time),
                c.state,
                c.what.join(", "),
                if c.can_undo() {
                    format!("Press Enter to roll it back, or run:\n  {}", c.command())
                } else {
                    "Already undone or never applied; nothing to roll back.".to_owned()
                }
            ),
            action: c.can_undo().then(|| {
                // The list is newest first.
                let newer = changes[..at]
                    .iter()
                    .any(|n| n.can_undo() && n.what.iter().any(|w| c.what.contains(w)));
                let warning = if newer {
                    " A newer change of the same setting is active; this would replace its value."
                } else {
                    ""
                };
                (
                    "ROLLBACK",
                    format!("Roll back {}?{warning}", c.what.join(", ")),
                )
            }),
        })
        .collect()
}

fn diagnosis_items() -> Vec<Item> {
    let mut items = vec![match crate::diagnose::run(Path::new("/"), 5, None) {
        Ok(d) => Item {
            label: "What is slow right now".into(),
            detail: d.render(),
            action: None,
        },
        Err(e) => Item {
            label: "What is slow right now".into(),
            detail: format!("Could not diagnose: {e:#}"),
            action: None,
        },
    }];
    items.push(Item {
        label: "Containers".into(),
        detail: crate::containers::scan().map_or_else(|e| format!("{e:#}"), |r| r.render()),
        action: None,
    });
    items
}

fn service_items() -> Vec<Item> {
    match ops::services_to_restart() {
        Ok(list) => list
            .into_iter()
            .map(|name| {
                let allowed = ops::may_restart(&name);
                Item {
                    detail: if allowed {
                        "Runs code that has since been updated.\n\nPress Enter to restart it. The service is unavailable for a moment."
                    } else {
                        "Runs code that has since been updated.\n\nTunewright does not restart this one: it can cut off your session. It restarts at the next reboot."
                    }
                    .to_owned(),
                    action: allowed.then(|| ("RESTART", format!("Restart {name}?"))),
                    label: name,
                }
            })
            .collect(),
        Err(e) => vec![Item {
            label: "Cannot check".into(),
            detail: format!("{e:#}"),
            action: None,
        }],
    }
}

impl ToolScreen {
    pub fn new(tool: Tool) -> Self {
        let mut screen = Self {
            tool,
            items: Vec::new(),
            changes: Vec::new(),
            selected: 0,
            scroll: 0,
            right_focus: tool == Tool::Diagnose,
            stage: Stage::Browse,
        };
        screen.reload();
        screen
    }

    fn reload(&mut self) {
        self.selected = 0;
        self.scroll = 0;
        self.stage = Stage::Browse;
        if self.tool == Tool::History {
            self.changes = ops::history(Path::new("/"));
            self.items = history_items(&self.changes);
            return;
        }
        // Sampling and needrestart take seconds; keep the screen alive meanwhile.
        let (tx, rx) = mpsc::channel();
        let tool = self.tool;
        std::thread::spawn(move || {
            let _ = tx.send(if tool == Tool::Diagnose {
                diagnosis_items()
            } else {
                service_items()
            });
        });
        self.stage = Stage::Loading(rx);
    }

    pub fn poll(&mut self) {
        if let Stage::Loading(rx) = &self.stage {
            match rx.try_recv() {
                Ok(items) => {
                    self.items = items;
                    self.stage = Stage::Browse;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.stage = Stage::Browse,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn popup_kind(&self) -> Option<u8> {
        match self.stage {
            Stage::Loading(_) => Some(50),
            Stage::Consent { .. } => Some(51),
            Stage::Message { .. } => Some(52),
            Stage::Browse => None,
        }
    }

    fn act(&mut self) -> anyhow::Result<String> {
        match self.tool {
            Tool::History => {
                let change = &self.changes[self.selected];
                ops::undo(change).map(|_| "Rolled back.".to_owned())
            }
            Tool::Services => {
                let name = self.items[self.selected].label.clone();
                ops::restart_service(&name).map(|()| format!("{name} was restarted."))
            }
            Tool::Diagnose => Ok(String::new()),
        }
    }

    /// Handles a key. `false` means the screen should close.
    pub fn key(&mut self, code: KeyCode) -> bool {
        let action = self.items.get(self.selected).and_then(|i| i.action.clone());
        match &mut self.stage {
            Stage::Loading(_) => return code != KeyCode::Esc,
            Stage::Message { .. } => self.reload(),
            Stage::Consent { input } => match code {
                KeyCode::Esc => self.stage = Stage::Browse,
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if input.len() < 16 => input.push(c),
                KeyCode::Enter => {
                    let ok = action.is_some_and(|(word, _)| input.trim() == word);
                    self.stage = if !ok {
                        Stage::Message {
                            title: "Nothing changed",
                            text: "The confirmation did not match.".into(),
                        }
                    } else {
                        match self.act() {
                            Ok(text) => Stage::Message {
                                title: "Done",
                                text,
                            },
                            Err(e) => Stage::Message {
                                title: "Failed",
                                text: format!("{e:#}"),
                            },
                        }
                    };
                }
                _ => {}
            },
            Stage::Browse => match code {
                KeyCode::Esc | KeyCode::Char('q') => return false,
                KeyCode::Tab | KeyCode::BackTab => self.right_focus = !self.right_focus,
                KeyCode::Left => self.right_focus = false,
                KeyCode::Right => self.right_focus = true,
                KeyCode::Up if self.right_focus => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down if self.right_focus => self.scroll = self.scroll.saturating_add(1),
                KeyCode::Up => {
                    self.selected = self.selected.saturating_sub(1);
                    self.scroll = 0;
                }
                KeyCode::Down => {
                    self.selected = (self.selected + 1).min(self.items.len().saturating_sub(1));
                    self.scroll = 0;
                }
                KeyCode::Char('r') => self.reload(),
                KeyCode::Enter if action.is_some() => {
                    self.stage = Stage::Consent {
                        input: String::new(),
                    };
                }
                _ => {}
            },
        }
        true
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, tick: usize, open: f64) {
        let (title, empty) = match self.tool {
            Tool::History => (
                "History",
                "Tunewright has not changed anything here yet, or the journals need sudo to read.",
            ),
            Tool::Diagnose => ("Diagnosis", "Sampling the server…"),
            Tool::Services => (
                "Services to restart",
                "No service is waiting for a restart. Run with sudo for a complete answer.",
            ),
        };
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length((area.width * 40 / 100).clamp(30, 56)),
                Constraint::Min(30),
            ])
            .split(area);
        let block = panel(title).border_style(Style::default().fg(if self.right_focus {
            TRACK
        } else {
            ACCENT
        }));
        let rows: Vec<ListItem> = self
            .items
            .iter()
            .map(|i| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        if i.action.is_some() { "● " } else { "○ " },
                        Style::default().fg(if i.action.is_some() { GOOD } else { MUTED }),
                    ),
                    Span::raw(i.label.clone()),
                ]))
            })
            .collect();
        let list = List::new(rows)
            .highlight_style(
                Style::default()
                    .fg(INK)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▌ ")
            .block(block);
        let mut state = ListState::default();
        state.select((!self.items.is_empty()).then_some(self.selected));
        frame.render_stateful_widget(list, cols[0], &mut state);
        let text = self
            .items
            .get(self.selected)
            .map_or(empty, |i| i.detail.as_str())
            .to_owned();
        scroll_panel(
            frame,
            cols[1],
            "Details",
            highlight(&text, cols[1].width.saturating_sub(FRAME_W)),
            &mut self.scroll,
            self.right_focus,
        );
        match &self.stage {
            Stage::Browse => {}
            Stage::Loading(_) => {
                let lines = vec![
                    Line::from(pulse_bar(48, tick)),
                    Line::from(""),
                    Line::from("Reading the system. Nothing is changed."),
                ];
                modal(
                    frame,
                    "Please wait",
                    ACCENT,
                    lines,
                    &[("Esc", "cancel")],
                    60,
                    0,
                    open,
                );
            }
            Stage::Consent { input } => {
                let (word, question) = self
                    .items
                    .get(self.selected)
                    .and_then(|i| i.action.clone())
                    .unwrap_or_default();
                let lines = vec![
                    Line::from(question),
                    Line::from(""),
                    Line::from(format!("Type {word} and press Enter:")),
                    Line::from(vec![
                        Span::styled("› ", Style::default().fg(ACCENT)),
                        Span::raw(input.clone()),
                        Span::styled("▌", Style::default().fg(DIM)),
                    ]),
                ];
                modal(
                    frame,
                    "Confirm",
                    WARN,
                    lines,
                    &[("Enter", "confirm"), ("Esc", "cancel")],
                    70,
                    0,
                    open,
                );
            }
            Stage::Message { title, text } => {
                let lines = hanging(text.lines().map(|l| Line::from(l.to_owned())).collect(), 62);
                let color = if *title == "Done" { GOOD } else { WARN };
                modal(
                    frame,
                    title,
                    color,
                    lines,
                    &[("any key", "close")],
                    70,
                    0,
                    open,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_history_rows() {
        assert_eq!(utc(0), "1970-01-01 00:00");
        assert_eq!(utc(1_709_208_000), "2024-02-29 12:00");
        let change = Change {
            kind: ops::Kind::Settings,
            id: "1-1".into(),
            state: "rolled_back".into(),
            unix_time: 0,
            what: vec!["vm.swappiness".into()],
        };
        let items = history_items(std::slice::from_ref(&change));
        assert!(items[0].action.is_none(), "nothing to undo twice");
        let items = history_items(&[Change {
            state: "applied".into(),
            ..change
        }]);
        assert_eq!(items[0].action.as_ref().unwrap().0, "ROLLBACK");
    }
}
