//! "Package updates" screen: choose all, some or none, see what will happen, then run apt.
use crate::{
    software::{self, Entry},
    tui_theme::{
        ACCENT, BAD, DIM, FRAME_W, GOOD, INK, MUTED, TRACK, WARN, hanging, modal, panel,
        progress_bar, pulse_bar, scroll_panel,
    },
    updates::{self, Action, Package, Running},
};
use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{List, ListItem, ListState},
};
use std::{collections::BTreeSet, sync::mpsc};

/// What the screen asks the system to do. Tests replace these.
#[derive(Clone, Copy)]
pub struct Actions {
    pub list: fn() -> anyhow::Result<Vec<Package>>,
    pub simulate: fn(&Action) -> anyhow::Result<Vec<Package>>,
    pub start: fn(&Action) -> anyhow::Result<Running>,
    pub catalog: fn() -> anyhow::Result<Vec<Entry>>,
}

impl Actions {
    pub fn real() -> Self {
        Self {
            list: updates::available,
            simulate: updates::simulate,
            start: updates::start,
            catalog: software::catalog,
        }
    }
}

enum Stage {
    Browse,
    /// apt is working out the plan; this can take a minute, so it runs aside.
    Preparing {
        action: Action,
        /// The plan the person agreed to, when this is the check made just before running.
        approved: Option<Vec<Package>>,
        result: mpsc::Receiver<anyhow::Result<Vec<Package>>>,
    },
    /// The backup is being saved and apt started.
    Starting {
        refresh: bool,
        result: mpsc::Receiver<anyhow::Result<Running>>,
    },
    Consent {
        action: Action,
        changes: Vec<Package>,
        plan: String,
        input: String,
    },
    Running {
        run: Running,
        refresh: bool,
    },
    Message {
        title: &'static str,
        text: String,
    },
}

const WORD: &str = "UPGRADE";

fn word(action: &Action) -> &'static str {
    if matches!(action, Action::Install(_)) {
        "INSTALL"
    } else {
        WORD
    }
}

pub struct UpdateScreen {
    packages: Vec<Package>,
    /// The programs screen instead of the updates one.
    catalog: Option<Vec<Entry>>,
    chosen: BTreeSet<String>,
    selected: usize,
    scroll: u16,
    right_focus: bool,
    changed: bool,
    stage: Stage,
    actions: Actions,
}

impl UpdateScreen {
    pub fn new(packages: Vec<Package>, actions: Actions) -> Self {
        Self {
            packages,
            catalog: None,
            chosen: BTreeSet::new(),
            selected: 0,
            scroll: 0,
            right_focus: false,
            changed: false,
            stage: Stage::Browse,
            actions,
        }
    }

    /// The programs screen: pick tools and install them.
    pub fn software(actions: Actions) -> Self {
        let mut screen = Self::new(Vec::new(), actions);
        match (actions.catalog)() {
            Ok(list) => screen.catalog = Some(list),
            Err(e) => {
                screen.catalog = Some(Vec::new());
                screen.stage = Stage::Message {
                    title: "Not available",
                    text: format!("{e:#}"),
                };
            }
        }
        screen
    }

    pub fn installing(&self) -> bool {
        self.catalog.is_some()
    }

    fn rows(&self) -> usize {
        self.catalog.as_ref().map_or(self.packages.len(), Vec::len)
    }

    fn current_name(&self) -> Option<String> {
        match &self.catalog {
            Some(list) => list
                .get(self.selected)
                .filter(|e| !e.installed)
                .map(|e| e.name.to_owned()),
            None => self.packages.get(self.selected).map(|p| p.name.clone()),
        }
    }

    pub fn popup_kind(&self) -> Option<u8> {
        match self.stage {
            Stage::Preparing { .. } => Some(29),
            Stage::Starting { .. } => Some(28),
            Stage::Consent { .. } => Some(30),
            Stage::Message { .. } => Some(31),
            _ => None,
        }
    }

    /// Whether apt ran, so that the check should run again.
    pub fn changed(&self) -> bool {
        self.changed
    }

    pub fn running(&self) -> bool {
        matches!(self.stage, Stage::Running { .. } | Stage::Starting { .. })
    }

    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// Asks for consent for the whole list or the ticked packages.
    pub fn propose(&mut self, all: bool) {
        let names: Vec<String> = if self.chosen.is_empty() {
            self.current_name().into_iter().collect()
        } else {
            self.chosen.iter().cloned().collect()
        };
        let action = if self.installing() {
            Action::Install(names.clone())
        } else if all {
            Action::All
        } else {
            Action::Only(names.clone())
        };
        if self.rows() == 0 || (!all && names.is_empty()) {
            return;
        }
        self.plan(action, None);
    }

    fn plan(&mut self, action: Action, approved: Option<Vec<Package>>) {
        let (tx, result) = mpsc::channel();
        let simulate = self.actions.simulate;
        let asked = action.clone();
        std::thread::spawn(move || {
            let _ = tx.send(simulate(&asked));
        });
        self.stage = Stage::Preparing {
            action,
            approved,
            result,
        };
        self.scroll = 0;
    }

    /// The plan is ready: show it and ask for the word.
    fn prepared(&mut self, action: Action, changes: anyhow::Result<Vec<Package>>) {
        self.stage = match changes {
            Ok(changes) if changes.is_empty() => Stage::Message {
                title: "Nothing to do",
                text: "apt would not change anything. It may be holding these updates back.".into(),
            },
            Ok(changes) => {
                let list = changes
                    .iter()
                    .map(|p| {
                        let asked =
                            matches!(&action, Action::Install(names) if names.contains(&p.name));
                        if asked {
                            format!("  • {} {}", p.name, p.new)
                        } else if p.old.is_empty() {
                            format!("  • {} {} (new dependency)", p.name, p.new)
                        } else {
                            format!("  • {} {} → {}", p.name, p.old, p.new)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut plan = format!("{} package(s) will change:\n{list}", changes.len());
                if let Action::Install(names) = &action {
                    for name in names.iter().filter(|n| software::is_snap(n)) {
                        plan.push_str(&format!(
                            "\n\n{name} is the maker's official snap and is installed with full access to the system (classic)."
                        ));
                    }
                    for vendor in software::needed(names) {
                        plan.push_str(&format!(
                            "\n\nFirst connects the official {} repository\n{}\nwith its signing key, used for its own packages only.",
                            vendor.name, vendor.url
                        ));
                    }
                }
                Stage::Consent {
                    plan,
                    action,
                    changes,
                    input: String::new(),
                }
            }
            Err(error) => Stage::Message {
                title: if matches!(action, Action::Install(_)) {
                    "Cannot install"
                } else {
                    "Cannot upgrade"
                },
                text: format!("{error:#}"),
            },
        };
    }

    fn launch(&mut self, action: &Action) {
        self.scroll = 0;
        let (tx, result) = mpsc::channel();
        let start = self.actions.start;
        let asked = action.clone();
        std::thread::spawn(move || {
            let _ = tx.send(start(&asked));
        });
        self.stage = Stage::Starting {
            refresh: *action == Action::Refresh,
            result,
        };
    }

    /// Notices that apt has finished, either planning or upgrading.
    pub fn poll(&mut self) {
        if let Stage::Starting { refresh, result } = &self.stage {
            let refresh = *refresh;
            self.stage = match result.try_recv() {
                Ok(Ok(run)) => Stage::Running { run, refresh },
                Ok(Err(error)) => Stage::Message {
                    title: "Not started",
                    text: format!("{error:#}"),
                },
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Stage::Message {
                    title: "Not started",
                    text: "starting apt stopped unexpectedly".into(),
                },
            };
            return;
        }
        if let Stage::Preparing {
            action,
            approved,
            result,
        } = &self.stage
        {
            let ready = match result.try_recv() {
                Ok(changes) => changes,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("working out the plan stopped unexpectedly"))
                }
            };
            let action = action.clone();
            match (approved.clone(), ready) {
                // Run only what was shown: the lists may have changed since.
                (Some(approved), Ok(now)) if approved == now => self.launch(&action),
                (_, ready) => self.prepared(action, ready),
            }
            return;
        }
        let Stage::Running { run, refresh } = &mut self.stage else {
            return;
        };
        let status = match run.child.try_wait() {
            Ok(None) => return,
            Ok(Some(status)) => status.success(),
            Err(_) => false,
        };
        let log = run.log.display().to_string();
        let last = updates::tail(&run.log, 6);
        let refresh = *refresh;
        self.changed = true;
        if self.catalog.is_some()
            && let Ok(list) = (self.actions.catalog)()
        {
            self.catalog = Some(list);
        }
        let listed = (self.actions.list)();
        let list_error = listed.as_ref().err().map(|e| format!("{e:#}"));
        self.packages = listed.unwrap_or_default();
        self.chosen.clear();
        self.selected = self.selected.min(self.rows().saturating_sub(1));
        self.stage = if let (true, Some(error)) = (status, list_error) {
            Stage::Message {
                title: "Finished, but",
                text: format!(
                    "apt succeeded, but the updates could not be listed: {error}\nLog: {log}"
                ),
            }
        } else if status {
            let mut text = if self.catalog.is_some() && !refresh {
                "Installed.".to_owned()
            } else if refresh {
                format!(
                    "Package lists refreshed: {} update(s) waiting.",
                    self.packages.len()
                )
            } else {
                format!("Done. {} update(s) still waiting.", self.packages.len())
            };
            if !refresh && self.catalog.is_none() {
                text.push_str(
                    "\nPackages may have restarted their own services. Others that still need a restart are listed in the log.",
                );
                if updates::reboot_required() {
                    text.push_str("\nA reboot is required. Tunewright never reboots by itself.");
                }
            }
            text.push_str(&format!(
                "\nLog: {log}\nPress S on the main screen to restart services."
            ));
            Stage::Message {
                title: "Finished",
                text,
            }
        } else {
            Stage::Message {
                title: "apt failed",
                text: format!("{last}\n\nFull log: {log}"),
            }
        };
    }

    /// Handles a key. `false` means the screen should close.
    pub fn key(&mut self, code: KeyCode) -> bool {
        match &mut self.stage {
            // apt must finish: leaving would only hide it.
            Stage::Running { .. } | Stage::Starting { .. } => {}
            Stage::Message { .. } => self.stage = Stage::Browse,
            // Nothing has started yet, so this can be left at any time.
            Stage::Preparing { .. } => {
                if code == KeyCode::Esc {
                    self.stage = Stage::Browse;
                }
            }
            Stage::Consent {
                action,
                changes,
                input,
                ..
            } => match code {
                KeyCode::Esc => self.stage = Stage::Browse,
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down => self.scroll = self.scroll.saturating_add(1),
                KeyCode::Char(c) if input.len() < 16 => input.push(c),
                KeyCode::Enter => {
                    if input.trim() == word(action) {
                        let action = action.clone();
                        let changes = changes.clone();
                        self.plan(action, Some(changes));
                    } else {
                        self.stage = Stage::Message {
                            title: "Nothing changed",
                            text: "The confirmation did not match.".into(),
                        };
                    }
                }
                _ => {}
            },
            Stage::Browse => match code {
                KeyCode::Esc | KeyCode::Char('q' | 'U') => return false,
                KeyCode::Tab | KeyCode::BackTab => self.right_focus = !self.right_focus,
                KeyCode::Left => self.right_focus = false,
                KeyCode::Right => self.right_focus = true,
                KeyCode::Up if self.right_focus => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down if self.right_focus => self.scroll = self.scroll.saturating_add(1),
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down => {
                    self.selected = (self.selected + 1).min(self.rows().saturating_sub(1));
                }
                KeyCode::Char(' ') => {
                    if let Some(name) = self.current_name()
                        && !self.chosen.remove(&name)
                    {
                        self.chosen.insert(name);
                    }
                }
                // Tick everything missing in the category under the cursor.
                KeyCode::Char('a') if self.installing() => {
                    if let Some(list) = &self.catalog
                        && let Some(current) = list.get(self.selected)
                    {
                        self.chosen.extend(
                            list.iter()
                                .filter(|e| e.category == current.category && !e.installed)
                                .map(|e| e.name.to_owned()),
                        );
                    }
                }
                KeyCode::Char('s') => {
                    self.chosen = self
                        .packages
                        .iter()
                        .filter(|p| p.security)
                        .map(|p| p.name.clone())
                        .collect();
                }
                KeyCode::Char('n') => self.chosen.clear(),
                KeyCode::Char('a') => self.propose(true),
                KeyCode::Enter => self.propose(false),
                KeyCode::Char('r') => self.launch(&Action::Refresh),
                _ => {}
            },
        }
        true
    }

    fn summary(&self) -> Vec<Line<'static>> {
        let security = self.packages.iter().filter(|p| p.security).count();
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    format!("{:>4}  ", self.packages.len()),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::raw("updates waiting"),
            ]),
            Line::from(vec![
                Span::styled(
                    format!("{security:>4}  "),
                    Style::default()
                        .fg(if security > 0 { BAD } else { GOOD })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw("of them security"),
            ]),
            Line::from(vec![
                Span::styled(
                    format!("{:>4}  ", self.chosen.len()),
                    Style::default().fg(GOOD).add_modifier(Modifier::BOLD),
                ),
                Span::raw("ticked by you"),
            ]),
            Line::from(""),
        ];
        for (key, what) in [
            ("a", "upgrade everything"),
            ("Space", "tick a package"),
            ("s", "tick all security updates"),
            ("n", "clear the ticks"),
            ("Enter", "upgrade the ticked ones"),
            ("r", "refresh the package lists"),
            ("Esc", "skip for now"),
        ] {
            lines.push(Line::from(vec![
                Span::styled(format!("{key:<7}"), Style::default().fg(ACCENT)),
                Span::raw(what),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Upgrades cannot be rolled back and can restart services. The package list and /etc are saved first. Nothing is removed and the server is not rebooted.",
            Style::default().fg(WARN),
        )));
        lines
    }

    fn catalog_rows(&self, list: &[Entry]) -> Vec<ListItem<'static>> {
        let mut previous = "";
        list.iter()
            .flat_map(|e| {
                // A heading is a row of its own, so the cursor never sits on it.
                let heading = (e.category != previous).then(|| {
                    previous = e.category;
                    ListItem::new(Span::styled(
                        e.category.to_uppercase(),
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ))
                });
                let ticked = self.chosen.contains(e.name);
                let (mark, color) = if e.installed {
                    (" ✔  ", GOOD)
                } else if ticked {
                    ("[x] ", GOOD)
                } else {
                    ("[ ] ", MUTED)
                };
                let row = ListItem::new(Line::from(vec![
                    Span::styled(mark, Style::default().fg(color)),
                    Span::styled(
                        format!("{:<20}", e.name),
                        if e.installed {
                            Style::default().fg(DIM)
                        } else {
                            Style::default()
                        },
                    ),
                    Span::styled(e.about, Style::default().fg(DIM)),
                    Span::styled(
                        e.source
                            .filter(|_| !e.installed)
                            .map(|s| format!("  · from {s}"))
                            .unwrap_or_default(),
                        Style::default().fg(WARN),
                    ),
                ]));
                heading.into_iter().chain([row])
            })
            .collect()
    }

    fn catalog_summary(&self, list: &[Entry]) -> Vec<Line<'static>> {
        let installed = list.iter().filter(|e| e.installed).count();
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    format!("{installed:>3}  "),
                    Style::default().fg(GOOD).add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!("of {} already installed", list.len())),
            ]),
            Line::from(vec![
                Span::styled(
                    format!("{:>3}  ", self.chosen.len()),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::raw("ticked by you"),
            ]),
            Line::from(""),
        ];
        for name in &self.chosen {
            lines.push(Line::from(format!("  • {name}")));
        }
        if !self.chosen.is_empty() {
            lines.push(Line::from(""));
        }
        for (key, what) in [
            ("Space", "tick a program"),
            ("a", "tick the whole category"),
            ("n", "clear the ticks"),
            ("Enter", "install"),
            ("r", "refresh the package lists"),
            ("Esc", "back"),
        ] {
            lines.push(Line::from(vec![
                Span::styled(format!("{key:<7}"), Style::default().fg(ACCENT)),
                Span::raw(what),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Nothing is removed. Some programs start a service when installed.",
            Style::default().fg(WARN),
        )));
        lines
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, tick: usize, open: f64) {
        if let Stage::Running { run, refresh } = &self.stage {
            let title = if *refresh {
                "Refreshing the package lists"
            } else if self.catalog.is_some() {
                "Installing programs"
            } else {
                "Upgrading packages"
            };
            let width = area.width.saturating_sub(FRAME_W);
            let done = updates::progress(&std::fs::read_to_string(&run.log).unwrap_or_default());
            let gauge = match &done {
                Some((share, _)) => {
                    let mut spans = progress_bar(*share, usize::from(width.saturating_sub(7)));
                    spans.push(Span::styled(
                        format!("  {:>3.0}%", share * 100.0),
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ));
                    Line::from(spans)
                }
                // apt has not reported anything yet.
                None => Line::from(pulse_bar(usize::from(width), tick)),
            };
            let mut lines = vec![
                gauge,
                Line::from(done.map(|d| d.1).unwrap_or_default()),
                Line::from(Span::styled(
                    "Keys are ignored until apt ends. Losing the connection normally does not stop it.",
                    Style::default().fg(DIM),
                )),
                Line::from(""),
            ];
            let room = usize::from(area.height.saturating_sub(8));
            let tail = updates::tail(&run.log, room);
            lines.extend(hanging(
                tail.lines().map(|l| Line::from(l.to_owned())).collect(),
                width,
            ));
            let mut end = u16::MAX;
            scroll_panel(frame, area, title, lines, &mut end, true);
            return;
        }
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(area);
        let rows: Vec<ListItem> = if let Some(list) = &self.catalog {
            self.catalog_rows(list)
        } else {
            self.packages
                .iter()
                .map(|p| {
                    let ticked = self.chosen.contains(&p.name);
                    ListItem::new(Line::from(vec![
                        Span::styled(
                            if ticked { "[x] " } else { "[ ] " },
                            Style::default().fg(if ticked { GOOD } else { MUTED }),
                        ),
                        Span::styled(
                            if p.security { "SEC " } else { "    " },
                            Style::default().fg(BAD).add_modifier(Modifier::BOLD),
                        ),
                        Span::raw(format!("{:<28} ", p.name)),
                        Span::styled(p.new.clone(), Style::default().fg(DIM)),
                    ]))
                })
                .collect()
        };
        let count = self.rows();
        let mut block = panel(if self.installing() {
            "Programs"
        } else {
            "Package updates"
        })
        .border_style(Style::default().fg(if self.right_focus { TRACK } else { ACCENT }));
        if count > 0 {
            block = block.title_bottom(
                Line::from(format!(" {} of {count} ", self.selected + 1)).right_aligned(),
            );
        }
        if count == 0 {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(
                    "No updates are waiting according to the package lists on disk.\n\nPress r to refresh the lists.",
                )
                .wrap(ratatui::widgets::Wrap { trim: true })
                .block(block),
                cols[0],
            );
        } else {
            let list = List::new(rows)
                .highlight_style(
                    Style::default()
                        .bg(ACCENT)
                        .fg(INK)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("▌ ")
                .block(block);
            let mut state = ListState::default();
            // Category headings shift the programs down.
            let headings = self.catalog.as_ref().map_or(0, |list| {
                let shown = &list[..(self.selected + 1).min(list.len())];
                shown.chunk_by(|a, b| a.category == b.category).count()
            });
            state.select(Some(self.selected + headings));
            frame.render_stateful_widget(list, cols[0], &mut state);
        }
        let width = cols[1].width.saturating_sub(FRAME_W);
        let summary = match &self.catalog {
            Some(list) => self.catalog_summary(list),
            None => self.summary(),
        };
        let lines = hanging(summary, width);
        let mut side = if matches!(self.stage, Stage::Browse) {
            self.scroll
        } else {
            0
        };
        scroll_panel(
            frame,
            cols[1],
            "What to do",
            lines,
            &mut side,
            self.right_focus,
        );
        if matches!(self.stage, Stage::Browse) {
            self.scroll = side;
        }
        match &self.stage {
            Stage::Starting { .. } => {
                let lines = vec![
                    Line::from(pulse_bar(48, tick)),
                    Line::from(""),
                    Line::from("Saving the package list and /etc, then starting apt."),
                ];
                modal(
                    frame,
                    "Please wait",
                    ACCENT,
                    lines,
                    &[("wait", "do not close")],
                    60,
                    0,
                    open,
                );
            }
            Stage::Preparing { .. } => {
                let lines = vec![
                    Line::from(pulse_bar(48, tick)),
                    Line::from(""),
                    Line::from("apt is working out what will change."),
                    Line::from("With many updates this can take a minute."),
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
                action,
                plan,
                input,
                ..
            } => {
                let mut lines = vec![
                    Line::from(Span::styled(
                        format!("Type {} and press Enter:", word(action)),
                        Style::default().add_modifier(Modifier::BOLD),
                    )),
                    Line::from(vec![
                        Span::styled("› ", Style::default().fg(ACCENT)),
                        Span::raw(input.clone()),
                        Span::styled("▌", Style::default().fg(DIM)),
                    ]),
                    Line::from(Span::styled(
                        if matches!(action, Action::Install(_)) {
                            "Some programs start a service as soon as they are installed. Remove them later with apt."
                        } else {
                            "This cannot be rolled back. Services such as Docker or a database can restart while their packages are upgraded."
                        },
                        Style::default().fg(WARN),
                    )),
                    Line::from(""),
                ];
                lines.extend(plan.lines().map(|l| Line::from(l.to_owned())));
                modal(
                    frame,
                    if matches!(action, Action::Install(_)) {
                        "Confirm installation"
                    } else {
                        "Confirm upgrade"
                    },
                    WARN,
                    lines,
                    &[("Enter", "confirm"), ("↑/↓", "scroll"), ("Esc", "cancel")],
                    84,
                    self.scroll,
                    open,
                );
            }
            Stage::Message { title, text } => {
                let lines = text.lines().map(|l| Line::from(l.to_owned())).collect();
                let color = if *title == "Finished" { GOOD } else { WARN };
                modal(
                    frame,
                    title,
                    color,
                    lines,
                    &[("any key", "close")],
                    78,
                    0,
                    open,
                );
            }
            Stage::Browse | Stage::Running { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, security: bool) -> Package {
        Package {
            name: name.into(),
            old: "1".into(),
            new: "2".into(),
            security,
        }
    }

    fn screen() -> UpdateScreen {
        UpdateScreen::new(
            vec![package("openssl", true), package("curl", false)],
            Actions {
                list: || Ok(Vec::new()),
                simulate: |_| Ok(vec![package("openssl", true)]),
                catalog: || {
                    Ok(vec![
                        Entry {
                            category: "A",
                            name: "mc",
                            about: "",
                            installed: false,
                            managed: false,
                            method: crate::software::Method::None,
                            source: None,
                        },
                        Entry {
                            category: "A",
                            name: "nano",
                            about: "",
                            installed: true,
                            managed: true,
                            method: crate::software::Method::None,
                            source: None,
                        },
                    ])
                },
                start: |_| {
                    Ok(Running {
                        child: std::process::Command::new("true").spawn()?,
                        log: "/nonexistent".into(),
                    })
                },
            },
        )
    }

    fn typed(s: &mut UpdateScreen, word: &str) {
        while matches!(s.stage, Stage::Preparing { .. }) {
            s.poll();
        }
        word.chars().for_each(|c| {
            s.key(KeyCode::Char(c));
        });
        s.key(KeyCode::Enter);
    }

    #[test]
    fn nothing_runs_without_the_typed_word() {
        let mut s = screen();
        s.key(KeyCode::Char('a'));
        typed(&mut s, "upgrade");
        assert!(!s.running());
        s.key(KeyCode::Char('x'));
        s.key(KeyCode::Char('a'));
        typed(&mut s, WORD);
        while matches!(s.stage, Stage::Preparing { .. } | Stage::Starting { .. }) {
            s.poll();
        }
        assert!(s.running());
        assert!(s.key(KeyCode::Esc), "cannot leave while apt runs");
        assert!(s.running());
        while s.running() {
            s.poll();
        }
        assert!(s.packages().is_empty(), "the list is read again");
    }

    #[test]
    fn programs_are_ticked_by_category_and_installed_after_the_word() {
        let actions = screen().actions;
        let mut s = UpdateScreen::software(actions);
        s.key(KeyCode::Char('a'));
        assert_eq!(
            s.chosen.iter().collect::<Vec<_>>(),
            ["mc"],
            "not the installed one"
        );
        s.key(KeyCode::Enter);
        typed(&mut s, "UPGRADE");
        assert!(!s.running(), "the upgrade word does not install");
        s.key(KeyCode::Enter);
        s.key(KeyCode::Enter);
        typed(&mut s, "INSTALL");
        assert!(s.running() || matches!(s.stage, Stage::Preparing { .. }));
    }

    #[test]
    fn ticking_security_updates_and_skipping() {
        let mut s = screen();
        s.key(KeyCode::Char('s'));
        assert_eq!(s.chosen.iter().collect::<Vec<_>>(), ["openssl"]);
        s.key(KeyCode::Down);
        s.key(KeyCode::Char(' '));
        assert_eq!(s.chosen.len(), 2);
        s.key(KeyCode::Tab);
        assert!(s.right_focus);
        assert!(!s.key(KeyCode::Esc), "Esc skips");
    }
}
