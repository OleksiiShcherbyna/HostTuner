//! A shell on the server, inside the window: the system `ssh` under a pseudo-terminal, and its
//! screen drawn here, cell by cell.
use crate::{Twc, ui};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, Font,
    FontFallbacks, FontStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder,
    Pixels, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, TextAlign,
    TextRun, UnderlineStyle, Window, canvas, div, fill, point, px, size,
};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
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

/// The name the shell gives its window.
#[derive(Default)]
struct Title(String);

impl vt100::Callbacks for Title {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.0 = String::from_utf8_lossy(title).chars().take(40).collect();
    }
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
    parser: Arc<Mutex<vt100::Parser<Title>>>,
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
    let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(
        size.0,
        size.1,
        SCROLLBACK,
        Title::default(),
    )));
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

/// One character cell as it is to be drawn.
struct Cell {
    col: u16,
    text: String,
    wide: bool,
    front: Hsla,
    back: Option<Hsla>,
    bold: bool,
    italic: bool,
    underline: bool,
}

struct Colours {
    front: Hsla,
    back: Hsla,
    mark: Hsla,
    cursor: Hsla,
    light: bool,
}

/// What is on the screen now, with the cursor and the marked part painted in.
fn snapshot(
    screen: &vt100::Screen,
    cursor: Option<(u16, u16)>,
    selection: Option<((u16, u16), (u16, u16))>,
    colours: &Colours,
) -> Vec<Vec<Cell>> {
    let (rows, cols) = screen.size();
    (0..rows)
        .map(|row| {
            (0..cols)
                .filter_map(|col| {
                    let cell = screen.cell(row, col)?;
                    if cell.is_wide_continuation() {
                        return None;
                    }
                    let (mut front, mut back) = (color(cell.fgcolor()), color(cell.bgcolor()));
                    // Colours made for a dark ground are too pale on a light one.
                    if colours.light && back.is_none() {
                        front = front.map(|c| Hsla {
                            l: c.l.min(0.38),
                            ..c
                        });
                    }
                    if cell.inverse() {
                        (front, back) = (
                            Some(back.unwrap_or(colours.back)),
                            Some(front.unwrap_or(colours.front)),
                        );
                    }
                    if cursor == Some((row, col)) {
                        (front, back) = (Some(colours.back), Some(colours.cursor));
                    }
                    let marked = selection.is_some_and(|((r1, c1), (r2, c2))| {
                        (row, col) >= (r1, c1) && (row, col) < (r2, c2)
                    });
                    if marked {
                        back = Some(colours.mark);
                    }
                    let mut front = front.unwrap_or(colours.front);
                    if cell.dim() {
                        front = front.opacity(0.6);
                    }
                    let text = cell.contents().to_owned();
                    if text.is_empty() && back.is_none() {
                        return None;
                    }
                    Some(Cell {
                        col,
                        text,
                        wide: cell.is_wide(),
                        front,
                        back,
                        bold: cell.bold(),
                        italic: cell.italic(),
                        underline: cell.underline(),
                    })
                })
                .collect()
        })
        .collect()
}

/// The slanted and rounded ends of the segments of a fancy prompt, drawn to the full height of
/// the line so that they meet their segment without a gap. True when `glyph` was one of them.
fn separator(glyph: &str, at: Bounds<Pixels>, color: Hsla, window: &mut Window) -> bool {
    let (left, right) = (at.left(), at.right());
    let (top, bottom) = (at.top(), at.bottom());
    let middle = top + at.size.height / 2.;
    let mut path = PathBuilder::fill();
    match glyph {
        "\u{e0b0}" => {
            path.move_to(point(left, top));
            path.line_to(point(right, middle));
            path.line_to(point(left, bottom));
        }
        "\u{e0b2}" => {
            path.move_to(point(right, top));
            path.line_to(point(left, middle));
            path.line_to(point(right, bottom));
        }
        "\u{e0b4}" => {
            path.move_to(point(left, top));
            path.curve_to(point(right, middle), point(right, top));
            path.curve_to(point(left, bottom), point(right, bottom));
        }
        "\u{e0b6}" => {
            path.move_to(point(right, top));
            path.curve_to(point(left, middle), point(left, top));
            path.curve_to(point(right, bottom), point(left, bottom));
        }
        _ => return false,
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
    true
}

/// Every cell at its own place: grounds first, so that no seam shows between neighbours.
#[allow(clippy::too_many_arguments)]
fn paint(
    rows: &[Vec<Cell>],
    bounds: Bounds<Pixels>,
    wide: f32,
    high: f32,
    font: &Font,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let x = |col: u16| bounds.left() + px((f32::from(col) * wide).floor());
    for (row, cells) in rows.iter().enumerate() {
        let y = bounds.top() + px(row as f32 * high);
        let mut i = 0;
        while i < cells.len() {
            let Some(back) = cells[i].back else {
                i += 1;
                continue;
            };
            let start = cells[i].col;
            let mut end = start + if cells[i].wide { 2 } else { 1 };
            i += 1;
            while i < cells.len() && cells[i].col == end && cells[i].back == Some(back) {
                end += if cells[i].wide { 2 } else { 1 };
                i += 1;
            }
            window.paint_quad(fill(
                Bounds::new(point(x(start), y), size(x(end) - x(start), px(high))),
                back,
            ));
        }
        for cell in cells {
            if cell.text.is_empty() || cell.text == " " {
                continue;
            }
            let span = if cell.wide { 2 } else { 1 };
            let at = Bounds::new(
                point(x(cell.col), y),
                size(x(cell.col + span) - x(cell.col), px(high)),
            );
            if separator(&cell.text, at, cell.front, window) {
                continue;
            }
            let mut font = font.clone();
            if cell.bold {
                font.weight = FontWeight::BOLD;
            }
            if cell.italic {
                font.style = FontStyle::Italic;
            }
            let run = TextRun {
                len: cell.text.len(),
                font,
                color: cell.front,
                background_color: None,
                underline: cell.underline.then_some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                SharedString::from(cell.text.clone()),
                font_size,
                &[run],
                None,
            );
            let _ = line.paint(at.origin, px(high), TextAlign::Left, None, window, cx);
        }
    }
}

/// The fonts that hold the icons of fancy prompts, among those installed.
pub fn icon_fonts(cx: &App) -> Vec<String> {
    let mut found: Vec<String> = cx
        .text_system()
        .all_font_names()
        .into_iter()
        .filter(|n| n.contains("Nerd Font") || n.ends_with(" NF") || n.ends_with(" NFM"))
        .collect();
    // The set with nothing but symbols first, then the fixed-width ones.
    found.sort_by_key(|n| (!n.starts_with("Symbols"), !n.ends_with("Mono"), n.clone()));
    found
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

    fn toggle_full(&mut self, cx: &mut Context<Self>) {
        self.term_full = !self.term_full;
        cx.notify();
    }

    /// The strip of tabs on top of the screen, with what concerns the whole terminal.
    fn terminal_tabs(&self, id: u64, full: bool, cx: &mut Context<Self>) -> AnyElement {
        let shells = self.terminals.get(&id);
        let theme = cx.theme();
        let (ground, accent) = (theme.background, theme.primary);
        let (bright, quiet, hover) = (theme.foreground, theme.muted_foreground, theme.list_hover);
        let mut strip = h_flex()
            .w_full()
            .items_end()
            .gap_1()
            .px_2()
            .pt_1p5()
            .bg(theme.title_bar);
        for (at, session) in shells.iter().flat_map(|s| s.list.iter().enumerate()) {
            let active = shells.is_some_and(|s| s.active == at);
            let gone = session.closed.load(Ordering::Acquire);
            let number = session.number;
            let named = locked(&session.parser).callbacks().0.clone();
            let title = if named.is_empty() {
                format!("{} {number}", self.tr("tmTab"))
            } else {
                named
            };
            let dot = if gone {
                cx.theme().danger
            } else {
                cx.theme().success
            };
            let mut tab = h_flex()
                .id(SharedString::from(format!("term-tab-{id}-{number}")))
                .gap_2()
                .items_center()
                .h(px(32.))
                .pl_3()
                .pr_1()
                .max_w(px(260.))
                .rounded_t_md()
                .border_t_2()
                .cursor_pointer()
                .text_sm()
                .on_click(
                    cx.listener(move |this, _, window, cx| this.show_terminal(id, at, window, cx)),
                )
                .child(div().size(px(7.)).flex_none().rounded_full().bg(dot))
                .child(div().min_w_0().truncate().child(title))
                .child(
                    crate::ui::pill(SharedString::from(format!("term-close-{id}-{number}")))
                        .cursor_pointer()
                        .ghost()
                        .xsmall()
                        .label("✕")
                        .tooltip(self.tr("tmClose"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_terminal(id, at, window, cx)
                        })),
                );
            tab = if active {
                tab.bg(ground).border_color(accent).text_color(bright)
            } else {
                tab.border_color(gpui::transparent_black())
                    .text_color(quiet)
                    .hover(|d| d.bg(hover))
            };
            strip = strip.child(tab);
        }
        let tool = |key: &str, label: String, tip: String| {
            crate::ui::pill(SharedString::from(format!("term-{key}-{id}")))
                .cursor_pointer()
                .ghost()
                .small()
                .label(label)
                .tooltip(tip)
        };
        strip
            .child(
                div()
                    .pb_1()
                    .child(tool("new", "+".into(), self.tr("tmNew")).on_click(
                        cx.listener(move |this, _, window, cx| this.start_terminal(id, window, cx)),
                    )),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_1()
                    .pb_1()
                    .child(
                        tool("smaller", "A−".into(), self.tr("tmSmaller"))
                            .on_click(cx.listener(|this, _, _, cx| this.zoom_terminal(-1, cx))),
                    )
                    .child(
                        tool("bigger", "A+".into(), self.tr("tmBigger"))
                            .on_click(cx.listener(|this, _, _, cx| this.zoom_terminal(1, cx))),
                    )
                    .child(
                        tool("copy", self.tr("tmCopyShort"), self.tr("tmCopy")).on_click(
                            cx.listener(move |this, _, _, cx| this.terminal_copy(id, cx)),
                        ),
                    )
                    .child(
                        tool(
                            "full",
                            self.tr(if full { "tmShrink" } else { "tmFull" }),
                            "⌘⏎".into(),
                        )
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_full(cx))),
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
                        crate::ui::pill(SharedString::from(format!("snip-{id}-{at}")))
                            .cursor_pointer()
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
                        crate::ui::pill(SharedString::from(format!("snip-del-{id}-{at}")))
                            .cursor_pointer()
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
        vec![self.terminal_panel(id, false, window, cx)]
    }

    /// Tabs, screen and saved commands, in the page or over the whole window.
    pub fn terminal_panel(
        &mut self,
        id: u64,
        full: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The first visit opens a shell; closing the last tab does not open another by itself.
        if !self.terminals.contains_key(&id) && !self.terminal_errors.contains_key(&id) {
            self.start_terminal(id, window, cx);
        }
        if let Some(error) = self.terminal_errors.get(&id) {
            let message = tw_client::i18n::error_text(self.m.lang, error);
            return v_flex()
                .gap_3()
                .child(ui::banner(cx, message, true))
                .child(
                    ui::row().child(
                        crate::ui::pill(SharedString::from(format!("term-again-{id}")))
                            .cursor_pointer()
                            .label(self.tr("tmAgain"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.terminal_errors.remove(&id);
                                this.start_terminal(id, window, cx);
                            })),
                    ),
                )
                .into_any_element();
        }
        let icons = match &self.icon_fonts {
            Some(found) => found.clone(),
            None => {
                let found = icon_fonts(cx);
                self.icon_fonts = Some(found.clone());
                found
            }
        };
        let tabs = self.terminal_tabs(id, full, cx);
        let snippets = self.snippets(id, window, cx);
        let font_size = crate::themes::code_size(&self.prefs);
        let high = (font_size * 1.35).round();
        let theme = cx.theme();
        let colours = Colours {
            front: theme.foreground,
            back: theme.background,
            mark: theme.primary.opacity(0.35),
            cursor: theme.primary,
            light: crate::ui::LIGHT.load(Ordering::Relaxed),
        };
        // A font with the icons of the prompt, unless another was chosen.
        let family = match icons
            .iter()
            .find(|n| n.ends_with("Mono") && !n.starts_with("Symbols"))
        {
            Some(nerd) if self.prefs.code_font.is_empty() => SharedString::from(nerd.clone()),
            _ => theme.mono_font_family.clone(),
        };
        let border = theme.border;
        let ground = theme.background;
        let bar = theme.title_bar;
        let font = Font {
            family,
            fallbacks: Some(FontFallbacks::from_fonts(icons.clone())),
            ..gpui::font("monospace")
        };
        let screen_area: AnyElement =
            match self.session(id) {
                None => div()
                    .p_6()
                    .child(ui::muted(cx, self.tr("tmNone")))
                    .into_any_element(),
                Some(session) => {
                    let focused = session.focus.is_focused(window);
                    let gone = session.closed.load(Ordering::Acquire);
                    let rows = {
                        let parser = locked(&session.parser);
                        let screen = parser.screen();
                        let shown = !gone && !screen.hide_cursor() && screen.scrollback() == 0;
                        let cursor = (shown && focused).then(|| screen.cursor_position());
                        snapshot(screen, cursor, session.selection.map(ordered), &colours)
                    };
                    let (pipe, parser, dirty, geometry) = (
                        session.pipe.clone(),
                        session.parser.clone(),
                        session.dirty.clone(),
                        session.geometry.clone(),
                    );
                    let focus = session.focus.clone();
                    let drawn = canvas(
                        move |bounds, window, _| {
                            let text = window.text_system();
                            let font_id = text.resolve_font(&font);
                            let wide = f32::from(
                                text.advance(font_id, px(font_size), 'm')
                                    .map_or(px(8.), |s| s.width),
                            );
                            let cols = (f32::from(bounds.size.width) / wide).floor() as u16;
                            let lines = (f32::from(bounds.size.height) / high).floor() as u16;
                            let fits = (lines.max(5), cols.max(20));
                            *locked(&geometry) = Geometry {
                                left: f32::from(bounds.origin.x),
                                top: f32::from(bounds.origin.y),
                                wide,
                                high,
                            };
                            // The server is told how many lines and columns fit.
                            let mut pipe = locked(&pipe);
                            if pipe.size != fits {
                                pipe.size = fits;
                                let _ = pipe.master.resize(PtySize {
                                    rows: fits.0,
                                    cols: fits.1,
                                    pixel_width: 0,
                                    pixel_height: 0,
                                });
                                locked(&parser).screen_mut().set_size(fits.0, fits.1);
                                dirty.store(true, Ordering::Release);
                            }
                            (wide, font)
                        },
                        move |bounds, (wide, font), window, cx| {
                            paint(&rows, bounds, wide, high, &font, px(font_size), window, cx)
                        },
                    )
                    .size_full();
                    div()
                        .id(SharedString::from(format!("term-{id}")))
                        .key_context("Terminal")
                        .track_focus(&focus)
                        .size_full()
                        .px_3()
                        .py_2()
                        .cursor_text()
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
                                    "enter" => this.toggle_full(cx),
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
                            if let Some(bytes) =
                                key_bytes(&k.key, k.key_char.as_deref(), mods, app_cursor)
                            {
                                this.terminal_send(id, &bytes);
                                cx.stop_propagation();
                            }
                        }))
                        // Keys the window itself would otherwise take.
                        .on_action(cx.listener(move |this, _: &TerminalTab, _, _| {
                            this.terminal_send(id, b"\t")
                        }))
                        .on_action(cx.listener(move |this, _: &TerminalBackTab, _, _| {
                            this.terminal_send(id, b"\x1b[Z")
                        }))
                        .on_action(cx.listener(move |this, _: &TerminalPalette, _, _| {
                            this.terminal_send(id, &[11])
                        }))
                        .on_action(cx.listener(
                            move |this, _: &gpui_component::input::Paste, _, cx| {
                                this.terminal_paste(id, cx)
                            },
                        ))
                        .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                            if let Some(s) = this.session(id) {
                                let moved = f32::from(event.delta.pixel_delta(px(high)).y) / high;
                                let mut parser = locked(&s.parser);
                                let at = parser.screen().scrollback() as isize;
                                let to = (at + moved.round() as isize).max(0) as usize;
                                parser.screen_mut().set_scrollback(to);
                                drop(parser);
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .child(drawn)
                        .into_any_element()
                }
            };
        let hint = ui::muted(cx, self.tr("tmHint")).text_xs();
        let frame = v_flex()
            .w_full()
            .overflow_hidden()
            .border_color(border)
            .child(tabs);
        let frame = if full {
            frame.size_full()
        } else {
            let height = (f32::from(window.viewport_size().height) - 150.).max(320.);
            frame.h(px(height)).border_1().rounded_lg()
        };
        frame
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .bg(ground)
                    .child(screen_area),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .px_3()
                    .py_1p5()
                    .bg(bar)
                    .border_t_1()
                    .border_color(border)
                    .child(snippets)
                    .child(hint),
            )
            .into_any_element()
    }
}
