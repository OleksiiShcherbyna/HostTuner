//! Look and feel of the TUI: colors, borders, stepper, key hints and text highlighting.
use crate::wizard::STEPS;
use ratatui::{
    layout::{Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Clear, Padding, Paragraph, Scrollbar, ScrollbarOrientation,
        ScrollbarState,
    },
};

/// One palette for the whole TUI. Body text keeps the terminal's own color.
pub const ACCENT: Color = Color::Rgb(167, 139, 250);
pub const ACCENT2: Color = Color::Rgb(45, 212, 191);
pub const MUTED: Color = Color::Rgb(148, 163, 184);
pub const DIM: Color = Color::Rgb(100, 116, 139);
pub const TRACK: Color = Color::Rgb(71, 85, 105);
pub const INK: Color = Color::Rgb(15, 23, 42);
pub const GOOD: Color = Color::Rgb(74, 222, 128);
pub const WARN: Color = Color::Rgb(251, 191, 36);
pub const BAD: Color = Color::Rgb(248, 113, 113);

/// Columns taken by a panel's borders and inner margins.
pub const FRAME_W: u16 = 6;

fn frame(color: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
}

fn heading(title: &str, color: Color) -> Span<'static> {
    Span::styled(
        format!(" {} ", title.to_uppercase()),
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    )
}

pub fn panel(title: &str) -> Block<'static> {
    frame(TRACK)
        .padding(Padding::new(2, 2, 1, 0))
        .title(heading(title, ACCENT))
}

pub fn untitled() -> Block<'static> {
    frame(TRACK).padding(Padding::horizontal(2))
}

/// Panel for something that needs a decision (yellow) or warns (red).
pub fn alert(title: &str, color: Color) -> Block<'static> {
    frame(color)
        .padding(Padding::new(2, 2, 1, 0))
        .title(heading(title, color))
}

/// A low alert without the top margin, for one or two lines above other panels.
pub fn banner(title: &str, color: Color) -> Block<'static> {
    frame(color)
        .padding(Padding::horizontal(2))
        .title(heading(title, color))
}

/// A popup over the dimmed screen: it grows into place, then shows its text and buttons.
/// `open` is 0.0..=1.0.
#[allow(clippy::too_many_arguments)]
pub fn modal(
    frame: &mut ratatui::Frame,
    title: &str,
    color: Color,
    lines: Vec<Line<'static>>,
    buttons: &[(&str, &str)],
    max_width: u16,
    scroll: u16,
    open: f64,
) {
    let area = frame.area();
    let buffer = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buffer[(x, y)];
            cell.fg = TRACK;
            cell.bg = Color::Reset;
            cell.modifier = Modifier::empty();
        }
    }
    let width = area.width.saturating_sub(4).min(max_width).max(20);
    let lines = hanging(lines, width.saturating_sub(8));
    // Text, a gap, the buttons, the inner margins and the border.
    let wanted = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(6);
    let height = wanted.min(area.height.saturating_sub(2)).max(7);
    let eased = 1.0 - (1.0 - open.clamp(0.0, 1.0)).powi(3);
    let grow = |full: u16| (f64::from(full) * (0.5 + 0.5 * eased)).round() as u16;
    let (w, h) = (grow(width).min(area.width), grow(height).min(area.height));
    let rect = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    let shadow = Rect::new(rect.x + 2, rect.y + 1, rect.width, rect.height).intersection(area);
    let buffer = frame.buffer_mut();
    for y in shadow.top()..shadow.bottom() {
        for x in shadow.left()..shadow.right() {
            buffer[(x, y)].set_symbol(" ").set_bg(INK);
        }
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
        .padding(Padding::new(3, 3, 1, 1))
        .title(heading(title, color).into_centered_line());
    let mut block = block;
    let shown = height.saturating_sub(6);
    if open >= 1.0 && u16::try_from(lines.len()).unwrap_or(u16::MAX) > shown {
        block = block.title_bottom(
            Line::from(Span::styled(" ▲▼ scroll ", Style::default().fg(color))).right_aligned(),
        );
    }
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    // Content appears once the frame has its final size, so text does not jump while it grows.
    if open < 1.0 || inner.height < 3 {
        return;
    }
    let body = Rect::new(inner.x, inner.y, inner.width, inner.height - 2);
    let hidden = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_sub(body.height);
    frame.render_widget(Paragraph::new(lines).scroll((scroll.min(hidden), 0)), body);
    let mut row = Vec::new();
    for (i, (key, action)) in buttons.iter().enumerate() {
        if i > 0 {
            row.push(Span::raw("     "));
        }
        let mut cap = keycap(format!(" {key} "));
        cap.style.bg = Some(if i == 0 { color } else { MUTED });
        row.push(cap);
        row.push(Span::styled(
            format!("  {action}"),
            Style::default().add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(row).centered()),
        Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
    );
}

/// A panel with its own scroll position. When the text does not fit, a scrollbar and a line
/// count show that there is more; `focused` marks the panel the arrow keys move.
/// `scroll` is clamped so that it never runs past the end.
pub fn scroll_panel(
    frame: &mut ratatui::Frame,
    area: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    scroll: &mut u16,
    focused: bool,
) {
    let block = panel(title);
    let height = block.inner(area).height;
    let total = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let hidden = total.saturating_sub(height);
    *scroll = (*scroll).min(hidden);
    let color = if focused && hidden > 0 { ACCENT } else { TRACK };
    let mut block = block.border_style(Style::default().fg(color));
    if hidden > 0 {
        let below = hidden - *scroll;
        let note = match (*scroll > 0, below > 0) {
            (true, true) => format!(" ▲▼ {below} more below "),
            (false, true) => format!(" ▼ {below} more below "),
            _ => " ▲ end ".to_owned(),
        };
        block = block.title_bottom(
            Line::from(Span::styled(
                note,
                Style::default()
                    .fg(if focused { ACCENT } else { MUTED })
                    .add_modifier(Modifier::BOLD),
            ))
            .right_aligned(),
        );
    }
    frame.render_widget(
        Paragraph::new(lines).scroll((*scroll, 0)).block(block),
        area,
    );
    if hidden > 0 {
        let mut state = ScrollbarState::new(usize::from(hidden) + 1).position(usize::from(*scroll));
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .thumb_symbol("┃")
                .track_style(Style::default().fg(TRACK))
                .thumb_style(Style::default().fg(if focused { ACCENT } else { MUTED })),
            area.inner(Margin::new(0, 1)),
            &mut state,
        );
    }
}

/// Wraps lines so that a continuation starts under the text, not at the left edge. The indent is
/// the width of a leading label or bullet span, else the line's own spaces plus its bullet.
pub fn hanging(lines: Vec<Line<'static>>, width: u16) -> Vec<Line<'static>> {
    let width = usize::from(width).max(8);
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        if text.chars().count() <= width {
            out.push(line);
            continue;
        }
        let label = line.spans.first().filter(|s| {
            line.spans.len() > 1 && s.content.ends_with(' ') && !s.content.trim().is_empty()
        });
        let indent = label.map_or_else(
            || {
                let rest = text.trim_start_matches(' ');
                let bullet = ["• ", "- ", "› "].iter().any(|b| rest.starts_with(b));
                text.len() - rest.len() + if bullet { 2 } else { 0 }
            },
            |s| s.content.chars().count(),
        );
        let indent = if indent > width / 2 { 0 } else { indent };
        let mut row: Vec<Span<'static>> = Vec::new();
        let mut used = 0;
        let mut has_word = false;
        for span in &line.spans {
            for word in span.content.split_inclusive(' ') {
                let len = word.trim_end().chars().count();
                if has_word && used + len > width {
                    out.push(Line::from(std::mem::take(&mut row)).style(line.style));
                    row.push(Span::raw(" ".repeat(indent)));
                    used = indent;
                    has_word = false;
                    if len == 0 {
                        continue;
                    }
                }
                has_word |= len > 0;
                used += word.chars().count();
                row.push(Span::styled(word.to_owned(), span.style));
            }
        }
        out.push(Line::from(row).style(line.style));
    }
    out
}

use std::sync::atomic::{AtomicBool, Ordering};

static NERD: AtomicBool = AtomicBool::new(true);

/// Icons come from a Nerd Font (Font Awesome glyphs). `TW_ICONS=plain` or the `i` key switches to
/// plain characters for terminals without such a font.
pub fn init_icons() {
    if std::env::var("TW_ICONS").is_ok_and(|v| v == "plain") {
        NERD.store(false, Ordering::Relaxed);
    }
}
pub fn toggle_icons() {
    NERD.fetch_xor(true, Ordering::Relaxed);
}
pub fn nerd() -> bool {
    NERD.load(Ordering::Relaxed)
}
fn pick(nerd_glyph: &'static str, plain: &'static str) -> &'static str {
    if nerd() { nerd_glyph } else { plain }
}

pub fn step_icon(i: usize) -> &'static str {
    const NERD_SET: [&str; 9] = [
        "\u{f002}", "\u{f05b}", "\u{f0e4}", "\u{f022}", "\u{f058}", "\u{f0ad}", "\u{f023}",
        "\u{f080}", "\u{f021}",
    ];
    const PLAIN: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    pick(NERD_SET[i % 9], PLAIN[i % 9])
}

pub fn purpose_icon(id: &str) -> &'static str {
    match id {
        "web" => pick("\u{f0ac}", "•"),
        "database" => pick("\u{f1c0}", "•"),
        "blockchain" => pick("\u{f0c1}", "•"),
        "low-latency" => pick("\u{f0e7}", "•"),
        "files" => pick("\u{f07b}", "•"),
        _ => pick("\u{f128}", "•"),
    }
}

pub fn purpose_color(id: &str) -> Color {
    match id {
        "web" => Color::Rgb(80, 160, 255),
        "database" => Color::Rgb(240, 200, 80),
        "blockchain" => Color::Rgb(190, 120, 255),
        "low-latency" => Color::Rgb(255, 170, 60),
        "files" => Color::Rgb(90, 220, 130),
        _ => Color::Gray,
    }
}

pub mod glyph {
    use super::pick;
    pub fn ok() -> &'static str {
        pick("\u{f00c}", "+")
    }
    pub fn warn() -> &'static str {
        pick("\u{f071}", "!")
    }
    pub fn bad() -> &'static str {
        pick("\u{f057}", "x")
    }
    pub fn info() -> &'static str {
        pick("\u{f05a}", "i")
    }
    pub fn up() -> &'static str {
        pick("\u{f062}", "^")
    }
    pub fn down() -> &'static str {
        pick("\u{f063}", "v")
    }
    pub fn flat() -> &'static str {
        pick("\u{f068}", "=")
    }
    pub fn server() -> &'static str {
        pick("\u{f233}", "")
    }
    pub fn keyboard() -> &'static str {
        pick("\u{f11c}", "")
    }
}

fn lerp(a: u8, b: u8, t: f64) -> u8 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8
}

/// Violet to teal, `t` in 0.0..=1.0.
pub fn gradient(t: f64) -> Color {
    Color::Rgb(lerp(167, 45, t), lerp(139, 212, t), lerp(250, 191, t))
}

fn cell(text: &'static str, color: Color) -> Span<'static> {
    Span::styled(text, Style::default().fg(color))
}

/// Thin progress line with half-cell precision. `fraction` is 0.0..=1.0.
pub fn progress_bar(fraction: f64, width: usize) -> Vec<Span<'static>> {
    let halves = (fraction.clamp(0.0, 1.0) * width as f64 * 2.0).round() as usize;
    (0..width)
        .map(|i| {
            let color = gradient(i as f64 / width.saturating_sub(1).max(1) as f64);
            if halves >= 2 * i + 2 {
                cell("━", color)
            } else if halves == 2 * i + 1 {
                cell("╸", color)
            } else {
                cell("─", TRACK)
            }
        })
        .collect()
}

/// Progress of unknown length: a comet that runs along the track.
pub fn pulse_bar(width: usize, tick: usize) -> Vec<Span<'static>> {
    let tail = (width / 4).max(4);
    let head = tick % (width + tail);
    (0..width)
        .map(|i| match head.checked_sub(i) {
            Some(back) if back < tail => cell("━", gradient(1.0 - back as f64 / tail as f64)),
            _ => cell("─", TRACK),
        })
        .collect()
}

/// Short step names that fit under one segment of the header bar.
const SHORT: [&str; 9] = [
    "Check", "Task", "Before", "Plan", "Consent", "Apply", "Access", "After", "Decide",
];

/// Three lines: the current step with the percentage, one bar segment per step, and the step
/// names aligned under their segments.
pub fn header(step: usize, width: u16, tick: usize) -> Vec<Line<'static>> {
    let total = STEPS.len();
    let width = usize::from(width.saturating_sub(FRAME_W)).max(total * 2);
    // Finished steps count fully; the current step counts as half done.
    let percent = format!("{}%", (step * 2 + 1) * 50 / total);
    let count = format!("{}  Step {} of {total}", step_icon(step), step + 1);
    let name = format!("   {}", STEPS[step]);
    let gap = width
        .saturating_sub(count.chars().count() + name.chars().count() + percent.chars().count());
    let top = Line::from(vec![
        Span::styled(count, Style::default().fg(MUTED)),
        Span::styled(name, Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(gap)),
        Span::styled(
            percent,
            Style::default().fg(ACCENT2).add_modifier(Modifier::BOLD),
        ),
    ]);

    let segment = (width - (total - 1)) / total;
    let extra = (width - (total - 1)) % total;
    let labels = segment >= 7;
    let mut bar = Vec::new();
    let mut names = Vec::new();
    for (i, short) in SHORT.iter().enumerate() {
        let w = segment + usize::from(i < extra);
        if i > 0 {
            bar.push(Span::raw(" "));
            names.push(Span::raw(" "));
        }
        let color = gradient(i as f64 / (total - 1) as f64);
        for x in 0..w {
            bar.push(match i.cmp(&step) {
                std::cmp::Ordering::Less => cell("━", color),
                // The running step: a light that moves inside its segment.
                std::cmp::Ordering::Equal if (tick / 2) % w == x => cell("━", Color::White),
                std::cmp::Ordering::Equal => cell("━", color),
                std::cmp::Ordering::Greater => cell("─", TRACK),
            });
        }
        let style = match i.cmp(&step) {
            std::cmp::Ordering::Less => Style::default().fg(MUTED),
            std::cmp::Ordering::Equal => Style::default().fg(color).add_modifier(Modifier::BOLD),
            std::cmp::Ordering::Greater => Style::default().fg(DIM),
        };
        names.push(Span::styled(format!("{short:<w$}"), style));
    }
    if !labels {
        names = vec![Span::styled(
            STEPS
                .get(step + 1)
                .map(|n| format!("Next: {n}"))
                .unwrap_or_default(),
            Style::default().fg(DIM),
        )];
    }
    vec![top, Line::from(bar), Line::from(names)]
}

/// Left and right parts of the main title.
pub fn title_parts(os: &str) -> (Line<'static>, Line<'static>) {
    let left = Line::from(vec![
        Span::styled(
            format!(" {} ", glyph::server()),
            Style::default().fg(ACCENT2),
        ),
        Span::styled(
            "TUNEWRIGHT",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  server tuning wizard ", Style::default().fg(MUTED)),
    ]);
    let right = Line::from(Span::styled(
        format!(" {os} · v{} ", env!("CARGO_PKG_VERSION")),
        Style::default().fg(DIM),
    ))
    .right_aligned();
    (left, right)
}

/// "key action" pairs rendered as keycaps.
pub fn hints(pairs: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, (key, action)) in pairs.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(keycap(format!(" {key} ")));
        spans.push(Span::styled(
            format!(" {action}"),
            Style::default().fg(MUTED),
        ));
    }
    Line::from(spans)
}

pub fn keycap(text: String) -> Span<'static> {
    Span::styled(
        text,
        Style::default()
            .fg(INK)
            .bg(ACCENT)
            .add_modifier(Modifier::BOLD),
    )
}

/// Colors headings, problem markers and verdict words in plain report text.
pub fn highlight(text: &str, width: u16) -> Vec<Line<'static>> {
    hanging(text.lines().map(highlight_line).collect(), width)
}

fn highlight_line(line: &str) -> Line<'static> {
    let trimmed = line.trim();
    let upper_heading = !trimmed.is_empty()
        && trimmed.len() > 3
        && trimmed.chars().all(|c| {
            c.is_ascii_uppercase()
                || c == ' '
                || c == '/'
                || c == '-'
                || c == '('
                || c == ')'
                || c == ':'
        });
    for (prefix, color) in [
        ("Apply (", GOOD),
        ("Already configured (", MUTED),
        ("Not supported (", WARN),
        ("Dangerous", BAD),
    ] {
        if trimmed.starts_with(prefix) {
            let icon = match prefix {
                "Apply (" => glyph::ok(),
                "Already configured (" => glyph::info(),
                "Not supported (" => glyph::warn(),
                _ => glyph::bad(),
            };
            return Line::from(Span::styled(
                format!("{icon} {line}"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
        }
    }
    if ["Conditions:", "Do not apply when:", "Source:"]
        .iter()
        .any(|k| trimmed.starts_with(k))
    {
        return Line::from(Span::styled(line.to_owned(), Style::default().fg(DIM)));
    }
    let style = if upper_heading
        || trimmed.ends_with(':') && !trimmed.contains("  ") && trimmed.len() < 40
    {
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else if trimmed.contains("PROBLEM")
        || trimmed.starts_with("Refused")
        || trimmed.contains("failed")
    {
        Style::default().fg(BAD)
    } else if trimmed.contains("WARNING")
        || trimmed.contains("unconfirmed")
        || trimmed.contains("Not verified")
    {
        Style::default().fg(WARN)
    } else if trimmed.contains("No difference") || trimmed.starts_with("Already") {
        Style::default().fg(MUTED)
    } else {
        Style::default()
    };
    Line::from(Span::styled(line.to_owned(), style))
}

/// Short description of each purpose for the start screen: (what we check, what may change).
pub fn purpose_info(id: &str) -> (&'static str, &'static [&'static str]) {
    match id {
        "web" => (
            "A site or API that many clients connect to.",
            &[
                "Connection queue size (net.core.somaxconn), only if the queue overflowed",
                "Network measurements with iperf3 when a peer is given",
            ],
        ),
        "database" => (
            "PostgreSQL, MySQL/MariaDB, MongoDB or Redis.",
            &[
                "Swappiness, only with a running database and swap pressure",
                "Disk scheduler; huge pages and THP are shown, never changed",
            ],
        ),
        "blockchain" => (
            "Ethereum execution and consensus clients, validators.",
            &[
                "Read-only node scan; keys are never read",
                "Testnet by default; mainnet needs a typed confirmation",
            ],
        ),
        "low-latency" => (
            "Trading, audio, real-time work.",
            &[
                "CPU governor and disk scheduler where the hardware allows",
                "Swappiness, only with swap pressure",
            ],
        ),
        "files" => (
            "SMB, NFS or FTP shares.",
            &[
                "Disk scheduler, only when a file service is running",
                "Buffer sizes are advice only",
            ],
        ),
        _ => (
            "Not sure yet. Look around without changing anything.",
            &[
                "Shows what the server is and what could be improved",
                "Nothing is applied in this mode",
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn progress_bar_fills_proportionally_with_half_cells() {
        assert_eq!(text(&progress_bar(0.0, 10)), "──────────");
        assert_eq!(text(&progress_bar(0.5, 10)), "━━━━━─────");
        assert_eq!(text(&progress_bar(0.55, 10)), "━━━━━╸────");
        assert_eq!(text(&progress_bar(1.0, 4)), "━━━━");
        assert_eq!(pulse_bar(20, 7).len(), 20);
    }

    #[test]
    fn long_lines_continue_under_their_text() {
        let rows = |line: Line<'static>| -> Vec<String> {
            hanging(vec![line], 16)
                .iter()
                .map(|l| text(&l.spans))
                .map(|s| s.trim_end().to_owned())
                .collect()
        };
        assert_eq!(
            rows(Line::from("  • alpha beta gamma delta")),
            ["  • alpha beta", "    gamma delta"]
        );
        assert_eq!(
            rows(Line::from(vec![
                Span::raw("CPU   "),
                Span::raw("four fast cores here")
            ])),
            ["CPU   four fast", "      cores here"]
        );
        assert_eq!(rows(Line::from("short")), ["short"]);
    }

    #[test]
    fn header_shows_percent_and_aligns_names_under_segments() {
        let row = |width: u16, i: usize| text(&header(3, width, 0)[i].spans);
        for width in [78, 220] {
            assert!(row(width, 0).contains("Step 4 of 9"));
            assert!(row(width, 0).ends_with('%'));
            let (bar, names) = (row(width, 1), row(width, 2));
            assert_eq!(bar.chars().count(), usize::from(width - FRAME_W));
            assert_eq!(bar.chars().count(), names.chars().count());
            for (i, gap) in bar.chars().enumerate().filter(|(_, c)| *c == ' ') {
                assert_eq!(names.chars().nth(i), Some(gap), "columns line up");
            }
        }
        assert!(row(60, 2).starts_with("Next: Consent"));
        assert!(!step_icon(0).is_empty() && !purpose_icon("web").is_empty());
    }
}
