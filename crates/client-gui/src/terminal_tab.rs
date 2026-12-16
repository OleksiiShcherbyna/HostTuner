//! A shell on the server, inside the window: the system `ssh` under a pseudo-terminal, and its
//! screen drawn here.
use crate::{Twc, ui};
use gpui::{
    AnyElement, ClipboardItem, Context, FocusHandle, Font, FontStyle, FontWeight, HighlightStyle,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels,
    ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    UnderlineStyle, Window, canvas, div, px,
};
use gpui_component::{ActiveTheme as _, button::Button, v_flex};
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

pub struct Session {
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
fn line(
    screen: &vt100::Screen,
    row: u16,
    cursor: Option<u16>,
    foreground: Hsla,
    background: Hsla,
    light: bool,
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

impl Twc {
    fn start_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let session = self
            .m
            .app
            .shell_command(id)
            .and_then(|command| open(command, focus.clone()));
        match session {
            Ok(session) => {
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
                self.terminals.insert(id, session);
                self.terminal_errors.remove(&id);
            }
            Err(error) => {
                self.terminals.remove(&id);
                self.terminal_errors.insert(id, error);
            }
        }
        cx.notify();
    }

    fn terminal_send(&mut self, id: u64, bytes: &[u8]) {
        if let Some(session) = self.terminals.get(&id) {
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
        let bracketed = self
            .terminals
            .get(&id)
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

    pub fn terminal_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.terminals.contains_key(&id) && !self.terminal_errors.contains_key(&id) {
            self.start_terminal(id, window, cx);
        }
        let again = |this: &Twc, cx: &mut Context<Self>| {
            Button::new(SharedString::from(format!("term-again-{id}")))
                .label(this.tr("tmAgain"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.terminals.remove(&id);
                    this.terminal_errors.remove(&id);
                    this.start_terminal(id, window, cx);
                }))
        };
        if let Some(error) = self.terminal_errors.get(&id) {
            let message = tw_client::i18n::error_text(self.m.lang, error);
            return vec![
                ui::banner(cx, message, true).into_any_element(),
                ui::row().child(again(self, cx)).into_any_element(),
            ];
        }
        let Some(session) = self.terminals.get(&id) else {
            return Vec::new();
        };
        let closed = session.closed.load(Ordering::Acquire);
        let focused = session.focus.is_focused(window);
        let (foreground, background) = (cx.theme().foreground, cx.theme().background);
        let family = cx.theme().mono_font_family.clone();
        let font_size = crate::themes::code_size(&self.prefs);
        let row_height = (font_size * 1.38).round();
        let light = crate::ui::LIGHT.load(Ordering::Relaxed);
        let lines: Vec<StyledText> = {
            let parser = locked(&session.parser);
            let screen = parser.screen();
            let (row, col) = screen.cursor_position();
            let shown = !closed && !screen.hide_cursor() && screen.scrollback() == 0;
            (0..screen.size().0)
                .map(|r| {
                    let cursor = (shown && focused && r == row).then_some(col);
                    line(screen, r, cursor, foreground, background, light)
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
        let height = (f32::from(window.viewport_size().height) - 300.).max(260.);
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
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(s) = this.terminals.get(&id) {
                    s.focus.clone().focus(window, cx);
                }
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let k = &event.keystroke;
                if k.modifiers.platform {
                    if k.key == "v" {
                        this.terminal_paste(id, cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                if k.modifiers.control && k.modifiers.shift && k.key == "v" {
                    this.terminal_paste(id, cx);
                    cx.stop_propagation();
                    return;
                }
                let app_cursor = this
                    .terminals
                    .get(&id)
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
                if let Some(s) = this.terminals.get(&id) {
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
        let mut bar = ui::row().child(again(self, cx)).child(
            Button::new(SharedString::from(format!("term-copy-{id}")))
                .label(self.tr("tmCopy"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(s) = this.terminals.get(&id) {
                        let text = locked(&s.parser).screen().contents();
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                })),
        );
        bar = bar.child(ui::muted(
            cx,
            self.tr(if closed { "tmClosed" } else { "tmHint" }),
        ));
        vec![bar.into_any_element(), view.into_any_element()]
    }
}
