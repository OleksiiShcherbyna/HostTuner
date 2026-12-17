//! "Fix problems" screen: the audit findings, what each fix changes, and applying one after the
//! same typed consent as `ht fix apply`.
use crate::{
    audit::{AuditItem, Severity},
    fixes::{self, FixKind},
    tui_theme::{
        ACCENT, BAD, DIM, FRAME_W, GOOD, INK, MUTED, WARN, hanging, highlight, modal, panel,
        scroll_panel,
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
use std::{collections::BTreeMap, path::Path};

/// What the screen asks the system to do. Tests replace these.
#[derive(Clone, Copy)]
pub struct Actions {
    pub preview: fn(&str) -> anyhow::Result<String>,
    pub apply: fn(&str) -> anyhow::Result<String>,
    pub undo: fn(&str) -> anyhow::Result<String>,
}

impl Actions {
    pub fn real() -> Self {
        Self {
            preview: |id| fixes::preview(Path::new("/"), id, &fixes::RealSsh),
            apply: |id| {
                crate::tui::ensure_root()?;
                fixes::apply(
                    Path::new("/"),
                    id,
                    true,
                    &fixes::RealSsh,
                    &crate::network_guard::SystemdFixGuard,
                )
            },
            undo: |tx| {
                crate::tui::ensure_root()?;
                fixes::rollback(
                    Path::new("/"),
                    tx,
                    &fixes::RealSsh,
                    &crate::network_guard::SystemdFixGuard,
                )
            },
        }
    }
}

enum Stage {
    Browse,
    /// Typing consent: which of the words, and what has been typed so far.
    Consent {
        word: usize,
        input: String,
    },
    UndoConsent {
        input: String,
    },
    Message {
        title: &'static str,
        text: String,
    },
}

/// The words `ht fix apply` asks for, each with its question.
fn consent_words(id: &str) -> Vec<(&'static str, &'static str)> {
    let mut words = vec![("APPLY", "Apply this change?")];
    if id == "ssh-password-off" {
        words.push((
            "KEY LOGIN OK",
            "Passwords will stop working. Continue only if you logged in with your SSH key from a separate session and it worked.",
        ));
    }
    words
}

fn advice(area: &str) -> &'static str {
    match area {
        "updates" => {
            "Press Esc, then U: upgrade everything or pick packages. Services can restart during the upgrade."
        }
        "firewall" => {
            "Check the current state:\n  sudo ufw status verbose\n  sudo nft list ruleset"
        }
        "ssh" => "Check what sshd really uses:\n  sudo sshd -T",
        _ => "There is no automatic fix for this. Review it by hand.",
    }
}

pub struct FixScreen {
    items: Vec<AuditItem>,
    selected: usize,
    /// Explanation of the selected item, computed once per selection.
    explanation: Option<(usize, String)>,
    scroll: u16,
    right_focus: bool,
    stage: Stage,
    /// Fix ID to the ID that undoes it.
    applied: BTreeMap<&'static str, String>,
    changed: bool,
    actions: Actions,
}

impl FixScreen {
    pub fn new(audit: &[AuditItem], actions: Actions) -> Self {
        let mut items: Vec<AuditItem> = audit
            .iter()
            .filter(|i| i.severity >= Severity::Warn)
            .cloned()
            .collect();
        items.sort_by_key(|i| (i.fix.is_none(), std::cmp::Reverse(i.severity)));
        Self {
            items,
            selected: 0,
            explanation: None,
            scroll: 0,
            right_focus: false,
            stage: Stage::Browse,
            applied: BTreeMap::new(),
            changed: false,
            actions,
        }
    }

    /// Whether the server was changed, so that the check should run again.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Which popup is open, so that its opening can be animated.
    pub fn popup_kind(&self) -> Option<u8> {
        match self.stage {
            Stage::Browse => None,
            Stage::Consent { word, .. } => Some(10 + word as u8),
            Stage::UndoConsent { .. } => Some(19),
            Stage::Message { .. } => Some(20),
        }
    }

    fn current_fix(&self) -> Option<&'static str> {
        self.items.get(self.selected).and_then(|i| i.fix)
    }

    /// Handles a key. `false` means the screen should close.
    pub fn key(&mut self, code: KeyCode) -> bool {
        match &mut self.stage {
            // Typed-ahead keys must not throw away the confirmation command.
            Stage::Message { .. } => {
                if matches!(code, KeyCode::Enter | KeyCode::Esc) {
                    self.stage = Stage::Browse;
                }
            }
            Stage::UndoConsent { input } => match code {
                KeyCode::Esc => self.stage = Stage::Browse,
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if input.len() < 8 => input.push(c),
                KeyCode::Enter => {
                    if input.trim() == "UNDO" {
                        self.undo();
                    } else {
                        self.stage = Stage::Browse;
                    }
                }
                _ => {}
            },
            Stage::Consent { word, input } => match code {
                KeyCode::Esc => self.stage = Stage::Browse,
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if input.len() < 24 => input.push(c),
                KeyCode::Enter => {
                    let word = *word;
                    let typed = input.clone();
                    self.consent(word, &typed);
                }
                _ => {}
            },
            Stage::Browse => match code {
                KeyCode::Esc | KeyCode::Char('q' | 'f' | 'p') => return false,
                KeyCode::Tab | KeyCode::BackTab => self.right_focus = !self.right_focus,
                KeyCode::Left => self.right_focus = false,
                KeyCode::Right => self.right_focus = true,
                KeyCode::Up if self.right_focus => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down if self.right_focus => self.scroll = self.scroll.saturating_add(1),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(5),
                KeyCode::PageDown => self.scroll = self.scroll.saturating_add(5),
                KeyCode::Up => {
                    self.selected = self.selected.saturating_sub(1);
                    self.scroll = 0;
                }
                KeyCode::Down => {
                    self.selected = (self.selected + 1).min(self.items.len().saturating_sub(1));
                    self.scroll = 0;
                }
                KeyCode::Enter => {
                    if let Some(id) = self.current_fix()
                        && !self.applied.contains_key(id)
                    {
                        self.stage = Stage::Consent {
                            word: 0,
                            input: String::new(),
                        };
                    }
                }
                KeyCode::Char('u')
                    if self
                        .current_fix()
                        .is_some_and(|id| self.applied.contains_key(id)) =>
                {
                    self.stage = Stage::UndoConsent {
                        input: String::new(),
                    };
                }
                _ => {}
            },
        }
        true
    }

    fn consent(&mut self, word: usize, typed: &str) {
        let Some(id) = self.current_fix() else {
            self.stage = Stage::Browse;
            return;
        };
        let words = consent_words(id);
        if typed.trim() != words[word].0 {
            self.stage = Stage::Message {
                title: "Nothing changed",
                text: "The confirmation did not match.".into(),
            };
        } else if word + 1 < words.len() {
            self.stage = Stage::Consent {
                word: word + 1,
                input: String::new(),
            };
        } else {
            self.stage = match (self.actions.apply)(id) {
                Ok(tx) => {
                    let text = if fixes::info(id).is_ok_and(|f| f.kind == FixKind::AutoUpdates) {
                        format!("Done.\n\nUndo: press u here, or run\n  sudo ht fix rollback {tx}")
                    } else {
                        format!(
                            "Applied for now. Do NOT close this session.\n\n1. Open a NEW terminal and log in to this server.\n2. If that works, run there within {} minutes:\n  sudo ht fix confirm {tx}\n\nIf you do nothing, the change is undone automatically.\nUndo now: press u here, or run\n  sudo ht fix rollback {tx}",
                            fixes::CONFIRM_WINDOW / 60
                        )
                    };
                    self.applied.insert(id, tx);
                    self.changed = true;
                    self.explanation = None;
                    Stage::Message {
                        title: "Applied",
                        text,
                    }
                }
                Err(error) => Stage::Message {
                    title: "Not applied",
                    text: format!("{error:#}"),
                },
            };
        }
    }

    fn undo(&mut self) {
        let Some((id, tx)) = self
            .current_fix()
            .and_then(|id| self.applied.get(id).map(|tx| (id, tx.clone())))
        else {
            return;
        };
        self.stage = match (self.actions.undo)(&tx) {
            Ok(_) => {
                self.applied.remove(id);
                self.changed = true;
                self.explanation = None;
                Stage::Message {
                    title: "Undone",
                    text: "The previous settings are active again.".into(),
                }
            }
            Err(error) => Stage::Message {
                title: "Undo failed",
                text: format!("{error:#}"),
            },
        };
    }

    fn explain(&mut self) -> &str {
        if self.explanation.as_ref().map(|e| e.0) != Some(self.selected) {
            let text = match self.items.get(self.selected) {
                None => "The check found no problems and no warnings.".into(),
                Some(item) => match item.fix {
                    Some(id) => {
                        let preview = (self.actions.preview)(id)
                            .unwrap_or_else(|e| format!("Could not prepare the fix: {e:#}"));
                        let state = match self.applied.get(id) {
                            Some(tx)
                                if fixes::info(id)
                                    .is_ok_and(|f| f.kind == FixKind::AutoUpdates) =>
                            {
                                format!("APPLIED. Undo: press u (ID {tx}).")
                            }
                            Some(tx) => format!(
                                "APPLIED. Confirm from a NEW session: sudo ht fix confirm {tx}. Undo: press u."
                            ),
                            None => "Press Enter to apply. You type APPLY to confirm.".into(),
                        };
                        format!("{}\n\n{state}\n\n{preview}", item.text)
                    }
                    None => format!(
                        "{}\n\nNo automatic fix.\n\n{}",
                        item.text,
                        advice(item.area)
                    ),
                },
            };
            self.explanation = Some((self.selected, text));
        }
        self.explanation.as_ref().map_or("", |e| e.1.as_str())
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, open: f64) {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length((area.width * 44 / 100).clamp(36, 56)),
                Constraint::Min(30),
            ])
            .split(area);
        let rows: Vec<ListItem> = self
            .items
            .iter()
            .map(|item| {
                let (mark, color) = match item.fix {
                    Some(id) if self.applied.contains_key(id) => ("done", GOOD),
                    Some(_) => ("fix ", ACCENT),
                    None => ("info", MUTED),
                };
                let dot = if item.severity == Severity::Problem {
                    BAD
                } else {
                    WARN
                };
                ListItem::new(Line::from(vec![
                    Span::styled("● ", Style::default().fg(dot)),
                    Span::styled(format!("{mark}  "), Style::default().fg(color)),
                    Span::raw(item.fix.map_or_else(
                        || item.area.to_owned(),
                        |id| {
                            fixes::info(id)
                                .map_or_else(|_| item.area.to_owned(), |f| f.title.to_owned())
                        },
                    )),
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
            .block(
                panel("Problems").border_style(Style::default().fg(if self.right_focus {
                    crate::tui_theme::TRACK
                } else {
                    ACCENT
                })),
            );
        let mut state = ListState::default();
        state.select((!self.items.is_empty()).then_some(self.selected));
        frame.render_stateful_widget(list, cols[0], &mut state);
        let width = cols[1].width.saturating_sub(FRAME_W);
        let text = self.explain().to_owned();
        scroll_panel(
            frame,
            cols[1],
            "What it does",
            highlight(&text, width),
            &mut self.scroll,
            self.right_focus,
        );
        match &self.stage {
            Stage::Browse => {}
            Stage::UndoConsent { input } => {
                let lines = vec![
                    Line::from("Undo this fix and restore the previous settings?"),
                    Line::from(""),
                    Line::from("Type UNDO and press Enter:"),
                    Line::from(format!("› {input}▌")),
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
            Stage::Consent { word, input } => {
                let id = self.current_fix().unwrap_or_default();
                let (expected, question) = consent_words(id)[*word];
                let title = fixes::info(id).map_or("Fix", |f| f.title);
                let lines = vec![
                    Line::from(Span::styled(
                        title,
                        Style::default().add_modifier(Modifier::BOLD),
                    )),
                    Line::from(""),
                    Line::from(question),
                    Line::from(""),
                    Line::from(format!("Type {expected} and press Enter:")),
                    Line::from(vec![
                        Span::styled("› ", Style::default().fg(ACCENT)),
                        Span::styled(input.clone(), Style::default().add_modifier(Modifier::BOLD)),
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
                let lines = hanging(text.lines().map(|l| Line::from(l.to_owned())).collect(), 60);
                let color = if matches!(*title, "Applied" | "Undone") {
                    GOOD
                } else {
                    WARN
                };
                modal(
                    frame,
                    title,
                    color,
                    lines,
                    &[("Enter", "close")],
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

    fn item(fix: Option<&'static str>) -> AuditItem {
        AuditItem {
            id: "",
            values: Vec::new(),
            area: "ssh",
            severity: Severity::Problem,
            text: "root".into(),
            fix,
        }
    }

    fn screen(fix: &'static str) -> FixScreen {
        FixScreen::new(
            &[item(None), item(Some(fix))],
            Actions {
                preview: |_| Ok("preview".into()),
                apply: |_| Ok("tx-1".into()),
                undo: |_| Ok(String::new()),
            },
        )
    }

    fn typed(s: &mut FixScreen, word: &str) {
        word.chars().for_each(|c| {
            s.key(KeyCode::Char(c));
        });
        s.key(KeyCode::Enter);
    }

    #[test]
    fn a_fix_needs_its_typed_word_and_can_be_undone() {
        let mut s = screen("ssh-root-login-off");
        assert_eq!(s.current_fix(), Some("ssh-root-login-off"), "fixable first");
        s.key(KeyCode::Enter);
        typed(&mut s, "apply");
        assert!(s.applied.is_empty(), "lower case is not consent");
        s.key(KeyCode::Enter);
        s.key(KeyCode::Enter);
        typed(&mut s, "APPLY");
        assert_eq!(s.applied.get("ssh-root-login-off").unwrap(), "tx-1");
        s.key(KeyCode::Enter);
        s.key(KeyCode::Char('u'));
        assert_eq!(s.applied.len(), 1, "undo asks first");
        typed(&mut s, "UNDO");
        assert!(s.applied.is_empty());
    }

    #[test]
    fn turning_passwords_off_needs_the_second_word() {
        let mut s = screen("ssh-password-off");
        s.key(KeyCode::Enter);
        typed(&mut s, "APPLY");
        assert!(s.applied.is_empty());
        typed(&mut s, "KEY LOGIN OK");
        assert_eq!(s.applied.len(), 1);
    }

    #[test]
    fn advice_only_items_cannot_be_applied() {
        let mut s = screen("ssh-root-login-off");
        s.key(KeyCode::Down);
        s.key(KeyCode::Enter);
        assert!(s.popup_kind().is_none());
        assert!(!s.key(KeyCode::Esc));
    }
}
