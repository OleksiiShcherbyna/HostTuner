//! A shell on the server, inside the window: the system `ssh` under a pseudo-terminal, and its
//! screen drawn here.
use crate::{Twc, ui};
use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Font, FontStyle,
    FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels,
    ScrollEvent, SharedString, Styled as _, StyledText, UnderlineStyle, Window, canvas, div, px,
};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    v_flex,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tw_client::terminal::{Mods, key_bytes};

gpui::actions!(terminal, [TerminalTab, TerminalBackTab, TerminalPalette]);

/// Lines kept above the screen.
const SCROLLBACK: usize = 5000;

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Pipe {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    size: (u16, u16),
}

/// Where the text of a terminal is on screen, noted while it is drawn.
#[derive(Default, Clone, Copy)]
struct Geometry {
    left: f32,
    top: f32,
    wide: f32,
    high: f32,
}

/// The shells open on one server, as tabs.
#[derive(Default)]
pub struct Shells {
    list: Vec<Session>,
    active: usize,
    opened: usize,
}

impl Shells {
    fn current(&self) -> Option<&Session> {
        self.list.get(self.active)
    }

    fn close(&mut self, at: usize) {
        if at < self.list.len() {
            self.list.remove(at);
            if self.active > at || self.active >= self.list.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
    }
}

pub struct Session {
    number: usize,
    /// The marked text: where the mouse went down and where it is now, as (row, column).
    selection: Option<((u16, u16), (u16, u16))>,
    selecting: bool,
    geometry: Arc<Mutex<Geometry>>,
    parser: Arc<Mutex<vt100::Parser>>,
    pipe: Arc<Mutex<Pipe>>,
    child: Box<dyn Child + Send + Sync>,
    dirty: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    focus: FocusHandle,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn open(command: std::process::Command, focus: FocusHandle) -> Result<Session, String> {
    let size = (24, 80);
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: size.0,
            cols: size.1,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
    let mut spawn = CommandBuilder::new(command.get_program());
    spawn.args(command.get_args());
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            spawn.env(key, value);
        }
    }
    spawn.env("TERM", "xterm-256color");
    let child = pair.slave.spawn_command(spawn).map_err(|e| e.to_string())?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let parser = Arc::new(Mutex::new(vt100::Parser::new(size.0, size.1, SCROLLBACK)));
    let dirty = Arc::new(AtomicBool::new(true));
    let closed = Arc::new(AtomicBool::new(false));
    let (screen, changed, ended) = (parser.clone(), dirty.clone(), closed.clone());
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buffer) {
            if n == 0 {
                break;
            }
            locked(&screen).process(&buffer[..n]);
            changed.store(true, Ordering::Release);
        }
        ended.store(true, Ordering::Release);
        changed.store(true, Ordering::Release);
    });
    Ok(Session {
        number: 1,
        selection: None,
        selecting: false,
        geometry: Arc::default(),
        parser,
        pipe: Arc::new(Mutex::new(Pipe {
            master: pair.master,
            writer,
            size,
        })),
        child,
        dirty,
        closed,
        focus,
    })
}

/// The colours a program names by number.
fn palette(n: u8) -> u32 {
    const BASE: [u32; 16] = [
        0x3f4451, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dae0, 0x6b7280,
        0xff7b86, 0xb1e18b, 0xffd88a, 0x74c0ff, 0xde8cff, 0x6bd5e0, 0xffffff,
    ];
    match n {
        0..=15 => BASE[n as usize],
        16..=231 => {
            let n = n - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * u32::from(v) };
            level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
        }
        _ => {
            let v = 8 + 10 * u32::from(n - 232);
            v << 16 | v << 8 | v
        }
    }
}

fn color(c: vt100::Color) -> Option<Hsla> {
    match c {
        vt100::Color::Default => None,
        vt100::Color::Idx(n) => Some(gpui::rgb(palette(n)).into()),
        vt100::Color::Rgb(r, g, b) => {
            Some(gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into())
        }
    }
}

/// One line of the screen as text with its colours.
#[allow(clippy::too_many_arguments)]
fn line(
    screen: &vt100::Screen,
    row: u16,
    cursor: Option<u16>,
    foreground: Hsla,
    background: Hsla,
    light: bool,
    marked: Option<(u16, u16)>,
    mark: Hsla,
) -> StyledText {
    let mut text = String::new();
    let mut runs: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for col in 0..screen.size().1 {
        let Some(cell) = screen.cell(row, col) else {
            break;
        };
        if cell.is_wide_continuation() {
            continue;
        }
        let start = text.len();
        match cell.contents() {
            "" => text.push(' '),
            contents => text.push_str(contents),
        }
        let (mut front, mut back) = (color(cell.fgcolor()), color(cell.bgcolor()));
        // Colours made for a dark ground are too pale on a light one.
        if light && back.is_none() {
            front = front.map(|c| Hsla {
                l: c.l.min(0.38),
                ..c
            });
        }
        if cell.inverse() != (cursor == Some(col)) {
            (front, back) = (
                Some(back.unwrap_or(background)),
                Some(front.unwrap_or(foreground)),
            );
        }
        if cell.dim() {
            front = Some(front.unwrap_or(foreground).opacity(0.6));
        }
        if marked.is_some_and(|(from, to)| col >= from && col < to) {
            back = Some(mark);
        }
        let style = HighlightStyle {
            color: front,
            background_color: back,
            font_weight: cell.bold().then_some(FontWeight::BOLD),
            font_style: cell.italic().then_some(FontStyle::Italic),
            underline: cell.underline().then_some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        };
        if style == HighlightStyle::default() {
            continue;
        }
        match runs.last_mut() {
            Some((range, last)) if range.end == start && *last == style => range.end = text.len(),
            _ => runs.push((start..text.len(), style)),
        }
    }
    StyledText::new(text).with_highlights(runs)
}

/// The marked part in reading order: from the first cell to one past the last.
fn ordered(selection: ((u16, u16), (u16, u16))) -> ((u16, u16), (u16, u16)) {
    let (a, b) = selection;
    let (first, last) = if a <= b { (a, b) } else { (b, a) };
    (first, (last.0, last.1.saturating_add(1)))
}

impl Geometry {
    fn cell(&self, x: f32, y: f32, size: (u16, u16)) -> (u16, u16) {
        let row = ((y - self.top) / self.high.max(1.)).floor().max(0.) as u16;
        let col = ((x - self.left) / self.wide.max(1.)).floor().max(0.) as u16;
        (
            row.min(size.0.saturating_sub(1)),
            col.min(size.1.saturating_sub(1)),
        )
    }
}

impl Twc {
    /// Opens one more shell on a server and shows it.
    fn start_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let session = self
            .m
            .app
            .shell_command(id)
            .and_then(|command| open(command, focus.clone()));
        match session {
            Ok(mut session) => {
                let (dirty, closed) = (session.dirty.clone(), session.closed.clone());
                // Redraws when the server has said something.
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                        let gone = closed.load(Ordering::Acquire);
                        if dirty.swap(false, Ordering::AcqRel)
                            && this.update(cx, |_, cx| cx.notify()).is_err()
                        {
                            break;
                        }
                        if gone {
                            break;
                        }
                    }
                })
                .detach();
                focus.focus(window, cx);
                let shells = self.terminals.entry(id).or_default();
                shells.opened += 1;
                session.number = shells.opened;
                shells.list.push(session);
                shells.active = shells.list.len() - 1;
                self.terminal_errors.remove(&id);
            }
            Err(error) => {
                self.terminal_errors.insert(id, error);
            }
        }
        cx.notify();
    }

    fn session(&self, id: u64) -> Option<&Session> {
        self.terminals.get(&id)?.current()
    }

    fn session_mut(&mut self, id: u64) -> Option<&mut Session> {
        let shells = self.terminals.get_mut(&id)?;
        shells.list.get_mut(shells.active)
    }

    fn show_terminal(&mut self, id: u64, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(shells) = self.terminals.get_mut(&id)
            && at < shells.list.len()
        {
            shells.active = at;
            shells.list[at].focus.clone().focus(window, cx);
        }
        cx.notify();
    }

    fn close_terminal(&mut self, id: u64, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(shells) = self.terminals.get_mut(&id) {
            shells.close(at);
            let now = shells.active;
            self.show_terminal(id, now, window, cx);
        }
    }

    fn terminal_send(&mut self, id: u64, bytes: &[u8]) {
        if let Some(session) = self.session_mut(id) {
            session.selection = None;
            // Typing brings the view back to the end.
            locked(&session.parser).screen_mut().set_scrollback(0);
            let mut pipe = locked(&session.pipe);
            let _ = pipe
                .writer
                .write_all(bytes)
                .and_then(|()| pipe.writer.flush());
            session.dirty.store(true, Ordering::Release);
        }
    }

    fn terminal_paste(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        self.terminal_type(id, &text);
    }

    /// Puts text on the command line, as pasting does.
    fn terminal_type(&mut self, id: u64, text: &str) {
        let bracketed = self
            .session(id)
            .is_some_and(|s| locked(&s.parser).screen().bracketed_paste());
        // A line break is what Enter sends.
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let text = if bracketed {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text
        };
        self.terminal_send(id, text.as_bytes());
    }

    /// Copies the marked text, or the whole screen when nothing is marked.
    fn terminal_copy(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session) = self.session(id) else {
            return;
        };
        let parser = locked(&session.parser);
        let screen = parser.screen();
        let text = match session.selection {
            Some(selection) => {
                let ((r1, c1), (r2, c2)) = ordered(selection);
                screen.contents_between(r1, c1, r2, c2)
            }
            None => screen.contents(),
        };
        drop(parser);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn zoom_terminal(&mut self, by: i32, cx: &mut Context<Self>) {
        let now = crate::themes::code_size(&self.prefs) as i32;
        self.prefs.code_size = (now + by).clamp(9, 28) as u32;
        self.prefs.save(&tw_client::state::config_dir());
        crate::themes::apply(&self.prefs, cx);
        cx.notify();
    }

    /// The box for a command to keep.
    fn snippet_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = &self.snippet_input {
            return input.clone();
        }
        let hint = self.tr("tmKeep");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.keep_snippet(window, cx);
            }
        })
        .detach();
        self.snippet_input = Some(input.clone());
        input
    }

    fn keep_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.snippet_input.clone() else {
            return;
        };
        let command = input.read(cx).value().trim().to_owned();
        if command.is_empty() || self.prefs.snippets.contains(&command) {
            return;
        }
        self.prefs.snippets.push(command);
        self.prefs.save(&tw_client::state::config_dir());
        input.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn terminal_tabs(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = ui::row().gap_1().flex_wrap();
        let shells = self.terminals.get(&id);
        for (at, session) in shells.iter().flat_map(|s| s.list.iter().enumerate()) {
            let active = shells.is_some_and(|s| s.active == at);
            let gone = session.closed.load(Ordering::Acquire);
            let number = session.number;
            let title = format!(
                "{} {number}{}",
                self.tr("tmTab"),
                if gone { " ×" } else { "" }
            );
            let mut tab = Button::new(SharedString::from(format!("term-tab-{id}-{number}")))
                .small()
                .label(title)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.show_terminal(id, at, window, cx)),
                );
            if active {
                tab = tab.primary();
            }
            bar = bar.child(
                ui::row().gap_0().child(tab).child(
                    Button::new(SharedString::from(format!("term-close-{id}-{number}")))
                        .ghost()
                        .xsmall()
                        .label("✕")
                        .tooltip(self.tr("tmClose"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_terminal(id, at, window, cx)
                        })),
                ),
            );
        }
        bar.child(
            Button::new(SharedString::from(format!("term-new-{id}")))
                .ghost()
                .small()
                .label("+")
                .tooltip(self.tr("tmNew"))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.start_terminal(id, window, cx)),
                ),
        )
        .into_any_element()
    }

    fn snippets(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let input = self.snippet_box(window, cx);
        let mut row = ui::row().gap_1().flex_wrap();
        for (at, command) in self.prefs.snippets.clone().into_iter().enumerate() {
            let typed = command.clone();
            row = row.child(
                ui::row()
                    .gap_0()
                    .child(
                        Button::new(SharedString::from(format!("snip-{id}-{at}")))
                            .small()
                            .label(command)
                            .tooltip(self.tr("tmRunHint"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.terminal_type(id, &typed);
                                if let Some(s) = this.session(id) {
                                    s.focus.clone().focus(window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("snip-del-{id}-{at}")))
                            .ghost()
                            .xsmall()
                            .label("✕")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if at < this.prefs.snippets.len() {
                                    this.prefs.snippets.remove(at);
                                    this.prefs.save(&tw_client::state::config_dir());
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        row.child(div().w(px(240.)).child(Input::new(&input).small()))
            .into_any_element()
    }

    pub fn terminal_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The first visit opens a shell; closing the last tab does not open another by itself.
        if !self.terminals.contains_key(&id) && !self.terminal_errors.contains_key(&id) {
            self.start_terminal(id, window, cx);
        }
        if let Some(error) = self.terminal_errors.get(&id) {
            let message = tw_client::i18n::error_text(self.m.lang, error);
            return vec![
                ui::banner(cx, message, true).into_any_element(),
                ui::row()
                    .child(
                        Button::new(SharedString::from(format!("term-again-{id}")))
                            .label(self.tr("tmAgain"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.terminal_errors.remove(&id);
                                this.start_terminal(id, window, cx);
                            })),
                    )
                    .into_any_element(),
            ];
        }
        let tabs = self.terminal_tabs(id, cx);
        let snippets = self.snippets(id, window, cx);
        let Some(session) = self.session(id) else {
            return vec![tabs, ui::muted(cx, self.tr("tmNone")).into_any_element()];
        };
        let closed = session.closed.load(Ordering::Acquire);
        let focused = session.focus.is_focused(window);
        let (foreground, background) = (cx.theme().foreground, cx.theme().background);
        let family = cx.theme().mono_font_family.clone();
        let font_size = crate::themes::code_size(&self.prefs);
        let row_height = (font_size * 1.38).round();
        let light = crate::ui::LIGHT.load(Ordering::Relaxed);
        let mark = cx.theme().primary.opacity(0.35);
        let selection = session.selection.map(ordered);
        let lines: Vec<StyledText> = {
            let parser = locked(&session.parser);
            let screen = parser.screen();
            let (row, col) = screen.cursor_position();
            let shown = !closed && !screen.hide_cursor() && screen.scrollback() == 0;
            (0..screen.size().0)
                .map(|r| {
                    let cursor = (shown && focused && r == row).then_some(col);
                    let marked = selection.and_then(|((r1, c1), (r2, c2))| {
                        (r >= r1 && r <= r2).then_some((
                            if r == r1 { c1 } else { 0 },
                            if r == r2 { c2 } else { u16::MAX },
                        ))
                    });
                    line(
                        screen, r, cursor, foreground, background, light, marked, mark,
                    )
                })
                .collect()
        };
        // The server is told how many lines and columns fit.
        let (pipe, parser, dirty) = (
            session.pipe.clone(),
            session.parser.clone(),
            session.dirty.clone(),
        );
        let font = Font {
            family: family.clone(),
            ..gpui::font("monospace")
        };
        let geometry = session.geometry.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let text = window.text_system();
                let font_id = text.resolve_font(&font);
                let wide: Pixels = text
                    .advance(font_id, px(font_size), 'm')
                    .map_or(px(8.), |size| size.width);
                let cols = (f32::from(bounds.size.width) / f32::from(wide)).floor() as u16;
                let rows = (f32::from(bounds.size.height) / row_height).floor() as u16;
                let size = (rows.max(5), cols.max(20));
                *locked(&geometry) = Geometry {
                    left: f32::from(bounds.origin.x),
                    top: f32::from(bounds.origin.y),
                    wide: f32::from(wide),
                    high: row_height,
                };
                let mut pipe = locked(&pipe);
                if pipe.size != size {
                    pipe.size = size;
                    let _ = pipe.master.resize(PtySize {
                        rows: size.0,
                        cols: size.1,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                    locked(&parser).screen_mut().set_size(size.0, size.1);
                    dirty.store(true, Ordering::Release);
                }
            },
            |_, _, _, _| {},
        )
        .size_full();
        let height = (f32::from(window.viewport_size().height) - 370.).max(240.);
        let focus = session.focus.clone();
        let view = div()
            .id(SharedString::from(format!("term-{id}")))
            .key_context("Terminal")
            .track_focus(&focus)
            .relative()
            .w_full()
            .h(px(height))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(if focused {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .bg(background)
            .text_color(foreground)
            .font_family(family)
            .text_size(px(font_size))
            .line_height(px(row_height))
            .overflow_hidden()
            // Drag to mark text; a plain click only takes the keyboard.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(s) = this.session_mut(id) {
                        s.focus.clone().focus(window, cx);
                        let size = locked(&s.pipe).size;
                        let at = locked(&s.geometry).cell(
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                            size,
                        );
                        s.selection = Some((at, at));
                        s.selecting = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if let Some(s) = this.session_mut(id)
                    && s.selecting
                {
                    let size = locked(&s.pipe).size;
                    let at = locked(&s.geometry).cell(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        size,
                    );
                    if let Some((_, end)) = &mut s.selection
                        && *end != at
                    {
                        *end = at;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                    if let Some(s) = this.session_mut(id) {
                        s.selecting = false;
                        if s.selection.is_some_and(|(a, b)| a == b) {
                            s.selection = None;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                // ⌘ on a Mac, Ctrl+Shift elsewhere: the keys of the window, not of the server.
                if k.modifiers.platform || (k.modifiers.control && k.modifiers.shift) {
                    match k.key.as_str() {
                        "c" => this.terminal_copy(id, cx),
                        "v" => this.terminal_paste(id, cx),
                        "t" => this.start_terminal(id, window, cx),
                        "w" => {
                            let at = this.terminals.get(&id).map_or(0, |s| s.active);
                            this.close_terminal(id, at, window, cx);
                        }
                        "k" => this.terminal_send(id, &[12]),
                        "=" | "+" => this.zoom_terminal(1, cx),
                        "-" | "_" => this.zoom_terminal(-1, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    return;
                }
                let app_cursor = this
                    .session(id)
                    .is_some_and(|s| locked(&s.parser).screen().application_cursor());
                let mods = Mods {
                    ctrl: k.modifiers.control,
                    alt: k.modifiers.alt,
                    shift: k.modifiers.shift,
                };
                if let Some(bytes) = key_bytes(&k.key, k.key_char.as_deref(), mods, app_cursor) {
                    this.terminal_send(id, &bytes);
                    cx.stop_propagation();
                }
            }))
            // Keys the window itself would otherwise take.
            .on_action(
                cx.listener(move |this, _: &TerminalTab, _, _| this.terminal_send(id, b"\t")),
            )
            .on_action(
                cx.listener(move |this, _: &TerminalBackTab, _, _| {
                    this.terminal_send(id, b"\x1b[Z")
                }),
            )
            .on_action(
                cx.listener(move |this, _: &TerminalPalette, _, _| this.terminal_send(id, &[11])),
            )
            .on_action(
                cx.listener(move |this, _: &gpui_component::input::Paste, _, cx| {
                    this.terminal_paste(id, cx)
                }),
            )
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if let Some(s) = this.session(id) {
                    let moved = f32::from(event.delta.pixel_delta(px(row_height)).y) / row_height;
                    let mut parser = locked(&s.parser);
                    let at = parser.screen().scrollback() as isize;
                    let to = (at + moved.round() as isize).max(0) as usize;
                    parser.screen_mut().set_scrollback(to);
                    drop(parser);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .absolute()
                    .top_2()
                    .left_2()
                    .right_2()
                    .bottom_2()
                    .child(measure),
            )
            .child(
                v_flex().children(
                    lines
                        .into_iter()
                        .map(|text| div().h(px(row_height)).whitespace_nowrap().child(text)),
                ),
            );
        let hint = ui::muted(cx, self.tr(if closed { "tmClosed" } else { "tmHint" })).text_xs();
        vec![
            tabs,
            snippets,
            view.into_any_element(),
            hint.into_any_element(),
        ]
    }
}
