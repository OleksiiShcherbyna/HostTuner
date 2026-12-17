//! History, diagnosis and service restarts: a list on the left, details on the right, and a
//! typed word before anything changes.
use crate::{
    ops::{self, Change},
    tui_care,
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
    widgets::{List, ListItem, ListState, Paragraph, Wrap},
};
use std::{path::Path, sync::mpsc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    History,
    Diagnose,
    Services,
    Cleanup,
    Baseline,
    Cve,
    Broken,
    Logs,
    Backups,
    Tree,
    People,
    Files,
    Timers,
}

pub struct Item {
    pub label: String,
    pub detail: String,
    /// What the row stands for, given to the action.
    pub key: String,
    /// Word to type and the question, when Enter can do something.
    pub action: Option<(&'static str, String)>,
    /// Further things, each on its own key.
    pub more: Vec<(char, &'static str, String)>,
}

enum Stage {
    Browse,
    Loading(mpsc::Receiver<Vec<Item>>),
    Consent {
        input: String,
        word: &'static str,
        question: String,
    },
    /// A new name or place for a file operation, typed before the word.
    Ask {
        input: String,
        prompt: &'static str,
        kind: char,
        from: String,
    },
    /// A confirmed action is running; the screen stays until it ends.
    Working(mpsc::Receiver<anyhow::Result<String>>),
    Message {
        title: &'static str,
        text: String,
    },
}

/// What the screen is for, in words for someone who does not run servers.
fn about(tool: Tool) -> &'static str {
    match tool {
        Tool::History => "What HostTuner changed here. Enter on a line rolls that change back.",
        Tool::Diagnose => {
            "For when the server is slow: what is short and who uses it. Changes nothing."
        }
        Tool::Services => {
            "Programs that run all the time (web, database, SSH). Enter starts or restarts, s stops, e switches start at boot."
        }
        Tool::Cleanup => {
            "What takes disk space and can be removed. Read the list before you confirm: removed files do not come back."
        }
        Tool::Baseline => {
            "Common safety recommendations this server does not meet. Where Enter works, the fix can be undone."
        }
        Tool::Cve => {
            "Known holes that the waiting updates close, the ones already used in attacks first."
        }
        Tool::Broken => {
            "Services and containers that crashed or keep restarting, with their last messages."
        }
        Tool::Logs => "Logs grow until the disk is full. Rotation keeps them small.",
        Tool::Backups => {
            "A nightly copy of important folders. The copies stay on this server: they do not survive a dead disk."
        }
        Tool::Tree => {
            "What takes the space, folder by folder. Enter opens, Backspace goes up, d deletes."
        }
        Tool::Files => {
            "Files of the server. Enter opens, Backspace goes up. n new folder, m move, c copy, p permissions, d delete."
        }
        Tool::Timers => {
            "What runs by itself: systemd timers and cron jobs. Enter runs a timer now, o switches it off or on."
        }
        Tool::People => {
            "Who can get in. Enter switches an account off or on, o gives or takes sudo. New users: sudo ht account add."
        }
    }
}

pub struct ToolScreen {
    tool: Tool,
    items: Vec<Item>,
    changes: Vec<Change>,
    selected: usize,
    scroll: u16,
    right_focus: bool,
    stage: Stage,
    /// The folder shown by the tree or the file browser.
    folder: String,
    /// The file change waiting for its word: kind, path, new name or mode.
    change: Option<(char, String, String)>,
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
            key: String::new(),
            more: Vec::new(),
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
            key: String::new(),
            more: Vec::new(),
            label: "What is slow right now".into(),
            detail: d.render(),
            action: None,
        },
        Err(e) => Item {
            key: String::new(),
            more: Vec::new(),
            label: "What is slow right now".into(),
            detail: format!("Could not diagnose: {e:#}"),
            action: None,
        },
    }];
    items.push(Item {
        key: String::new(),
        more: Vec::new(),
        label: "Containers".into(),
        detail: crate::containers::scan().map_or_else(|e| format!("{e:#}"), |r| r.render()),
        action: None,
    });
    items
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
            folder: if tool == Tool::Files { "/" } else { "/var" }.into(),
            change: None,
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
        let folder = self.folder.clone();
        std::thread::spawn(move || {
            let _ = tx.send(match tool {
                Tool::Diagnose => diagnosis_items(),
                Tool::Services => tui_care::services(),
                Tool::Tree => tui_care::folder(&folder),
                Tool::Files => tui_care::files(&folder),
                other => tui_care::items(other),
            });
        });
        self.stage = Stage::Loading(rx);
    }

    pub fn poll(&mut self) {
        if let Stage::Working(rx) = &self.stage {
            match rx.try_recv() {
                Ok(Ok(text)) => {
                    self.stage = Stage::Message {
                        title: "Done",
                        text,
                    }
                }
                Ok(Err(e)) => {
                    self.stage = Stage::Message {
                        title: "Failed",
                        text: format!("{e:#}"),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.stage = Stage::Browse,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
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
            Stage::Working(_) => Some(53),
            Stage::Consent { .. } | Stage::Ask { .. } => Some(51),
            Stage::Message { .. } => Some(52),
            Stage::Browse => None,
        }
    }

    fn job(&self, word: &str) -> tui_care::Job {
        let key = self
            .items
            .get(self.selected)
            .map(|i| i.key.clone())
            .unwrap_or_default();
        if let Some((kind, from, to)) = self.change.clone() {
            return tui_care::file_job(kind, from, to);
        }
        match self.tool {
            Tool::History => {
                let change = self.changes[self.selected].clone();
                Box::new(move || ops::undo(&change).map(|_| "Rolled back.".to_owned()))
            }
            tool => tui_care::job(tool, key, word),
        }
    }

    fn ask(&mut self, action: Option<(&'static str, String)>) {
        if let Some((word, question)) = action {
            self.stage = Stage::Consent {
                input: String::new(),
                word,
                question,
            };
        }
    }

    /// Enter in the file browser: into a folder, or the contents of a file beside the list.
    fn open_entry(&mut self) {
        let Some(item) = self.items.get_mut(self.selected) else {
            return;
        };
        if let Some(folder) = item.key.strip_suffix('/') {
            self.folder = if folder.is_empty() { "/" } else { folder }.to_owned();
            self.reload();
        } else {
            item.detail = tui_care::contents(&item.key);
            self.scroll = 0;
            self.right_focus = true;
        }
    }

    fn start_file_change(&mut self, kind: char) {
        let from = self
            .items
            .get(self.selected)
            .map(|i| i.key.trim_end_matches('/').to_owned())
            .unwrap_or_default();
        let prompt = match kind {
            'n' => "Name of the new folder:",
            'm' => "Move to (a full path, or a new name):",
            'c' => "Copy to (a full path, or a new name):",
            'p' => "Permissions, such as 644 or 755:",
            _ => "",
        };
        if kind != 'n' && from.is_empty() {
            return;
        }
        if kind == 'd' {
            self.confirm_file(kind, from, String::new());
        } else {
            self.stage = Stage::Ask {
                input: String::new(),
                prompt,
                kind,
                from,
            };
        }
    }

    fn confirm_file(&mut self, kind: char, from: String, typed: String) {
        let in_folder = |name: &str| {
            if name.starts_with('/') {
                name.to_owned()
            } else {
                format!("{}/{name}", self.folder.trim_end_matches('/'))
            }
        };
        let (word, question, to) = match kind {
            'n' => {
                let to = in_folder(&typed);
                ("CREATE", format!("Create the folder {to}?"), to)
            }
            'm' | 'c' => {
                let to = in_folder(&typed);
                let (word, verb) = if kind == 'm' {
                    ("MOVE", "Move")
                } else {
                    ("COPY", "Copy")
                };
                (word, format!("{verb} {from} to {to}?"), to)
            }
            'p' => ("CHANGE", format!("Set {from} to {typed}?"), typed),
            _ => (
                "DELETE",
                format!("Delete {from} for good? This cannot be undone."),
                String::new(),
            ),
        };
        self.change = Some((kind, from, to));
        self.ask(Some((word, question)));
    }

    /// Handles a key. `false` means the screen should close.
    pub fn key(&mut self, code: KeyCode) -> bool {
        let action = self.items.get(self.selected).and_then(|i| i.action.clone());
        match &mut self.stage {
            Stage::Loading(_) => return code != KeyCode::Esc,
            Stage::Working(_) => {}
            Stage::Message { .. } => {
                self.change = None;
                self.reload();
            }
            Stage::Ask {
                input,
                prompt: _,
                kind,
                from,
            } => match code {
                KeyCode::Esc => self.stage = Stage::Browse,
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if input.len() < 400 => input.push(c),
                KeyCode::Enter if !input.trim().is_empty() => {
                    let (kind, from, typed) = (*kind, from.clone(), input.trim().to_owned());
                    self.confirm_file(kind, from, typed);
                }
                _ => {}
            },
            Stage::Consent { input, word, .. } => match code {
                KeyCode::Esc => {
                    self.change = None;
                    self.stage = Stage::Browse;
                }
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if input.len() < 16 => input.push(c),
                KeyCode::Enter => {
                    let word = *word;
                    self.stage = if input.trim() != word {
                        Stage::Message {
                            title: "Nothing changed",
                            text: "The confirmation did not match.".into(),
                        }
                    } else {
                        let job = self.job(word);
                        let (tx, rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let _ = tx.send(job());
                        });
                        Stage::Working(rx)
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
                KeyCode::Backspace if matches!(self.tool, Tool::Tree | Tool::Files) => {
                    let up = Path::new(&self.folder).parent();
                    if let Some(up) = up.map(|p| p.display().to_string()) {
                        self.folder = up;
                        self.reload();
                    }
                }
                KeyCode::Enter if self.tool == Tool::Files => self.open_entry(),
                KeyCode::Char(c @ ('n' | 'm' | 'c' | 'p' | 'd')) if self.tool == Tool::Files => {
                    self.start_file_change(c);
                }
                // In the tree Enter opens a folder, and deleting has a key of its own.
                KeyCode::Enter if self.tool == Tool::Tree => {
                    let folder = self
                        .items
                        .get(self.selected)
                        .and_then(|i| i.key.strip_suffix('/'));
                    if let Some(folder) = folder.map(str::to_owned) {
                        self.folder = folder;
                        self.reload();
                    }
                }
                KeyCode::Char('d') if self.tool == Tool::Tree => self.ask(action),
                KeyCode::Enter => self.ask(action),
                KeyCode::Char(c) => {
                    let found = self
                        .items
                        .get(self.selected)
                        .and_then(|i| i.more.iter().find(|m| m.0 == c).map(|m| (m.1, m.2.clone())));
                    self.ask(found);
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
                "HostTuner has not changed anything here yet, or the journals need sudo to read.",
            ),
            Tool::Diagnose => ("Diagnosis", "Sampling the server…"),
            Tool::Cleanup => ("Cleanup", "Nothing to clean."),
            Tool::Baseline => (
                "Baseline check (CIS selection)",
                "Everything read has passed.",
            ),
            Tool::Cve => ("Security updates by CVE", "No security update is waiting."),
            Tool::Broken => ("What has failed", "Nothing has failed."),
            Tool::Logs => ("Large logs", "No log is over 50 MB."),
            Tool::Backups => ("Backups", "Run with sudo to see the backups."),
            Tool::Tree => (
                "Folders",
                "Empty, or not readable without sudo. Backspace goes up.",
            ),
            Tool::Services => ("Services", "systemd does not answer."),
            Tool::People => ("People", "Nobody to show."),
            Tool::Timers => ("Schedule", "No timers and no cron jobs."),
            Tool::Files => ("Files", "Empty. n makes a folder, Backspace goes up."),
        };
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Min(5)])
            .split(area);
        frame.render_widget(
            Paragraph::new(about(self.tool))
                .style(Style::default().fg(MUTED))
                .wrap(Wrap { trim: true }),
            rows[0],
        );
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length((area.width * 40 / 100).clamp(30, 56)),
                Constraint::Min(30),
            ])
            .split(rows[1]);
        let title = if matches!(self.tool, Tool::Tree | Tool::Files) {
            format!("{title}: {}", self.folder)
        } else {
            title.to_owned()
        };
        let block = panel(&title).border_style(Style::default().fg(if self.right_focus {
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
            Stage::Ask { input, prompt, .. } => {
                let lines = vec![
                    Line::from((*prompt).to_owned()),
                    Line::from(vec![
                        Span::styled("› ", Style::default().fg(ACCENT)),
                        Span::raw(input.clone()),
                        Span::styled("▌", Style::default().fg(DIM)),
                    ]),
                ];
                modal(
                    frame,
                    "Files",
                    ACCENT,
                    lines,
                    &[("Enter", "next"), ("Esc", "cancel")],
                    70,
                    0,
                    open,
                );
            }
            Stage::Working(_) => {
                let lines = vec![
                    Line::from(pulse_bar(48, tick)),
                    Line::from(""),
                    Line::from("Working. Please do not close the program."),
                ];
                modal(frame, "Please wait", WARN, lines, &[], 60, 0, open);
            }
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
            Stage::Consent {
                input,
                word,
                question,
            } => {
                let lines = vec![
                    Line::from(question.clone()),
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
