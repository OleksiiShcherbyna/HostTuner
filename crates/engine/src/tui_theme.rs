//! Look and feel of the TUI: colors, borders, stepper, key hints and text highlighting.
use crate::wizard::STEPS;
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders},
};

pub const ACCENT: Color = Color::Cyan;
pub const DIM: Color = Color::DarkGray;
pub const GOOD: Color = Color::Green;
pub const WARN: Color = Color::Yellow;
pub const BAD: Color = Color::Red;

pub fn panel(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(DIM))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
}

/// Panel for something that needs a decision (yellow) or warns (red).
pub fn alert(title: &str, color: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ))
}

/// Emoji icons with a default emoji presentation (two cells wide everywhere).
pub const STEP_ICONS: [&str; 9] = ["🔍", "🎯", "📏", "📋", "✅", "🔧", "🔐", "📊", "🔁"];

pub fn purpose_icon(id: &str) -> &'static str {
    match id {
        "web" => "🌐",
        "database" => "💾",
        "blockchain" => "🔗",
        "low-latency" => "⚡",
        "files" => "📁",
        _ => "🔍",
    }
}

fn lerp(a: u8, b: u8, t: f64) -> u8 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8
}

/// Smooth progress bar: eighth-block precision, a cyan-to-green gradient and a moving glint
/// on the leading edge. `fraction` is 0.0..=1.0.
pub fn smooth_bar(fraction: f64, width: usize, tick: usize) -> Vec<Span<'static>> {
    const EIGHTHS: [&str; 8] = ["█", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let exact = fraction.clamp(0.0, 1.0) * width as f64;
    let full = exact.floor() as usize;
    let part = ((exact - full as f64) * 8.0).round() as usize % 8;
    let glint = (tick / 2) % (full + 6).max(1);
    let mut spans = Vec::with_capacity(width);
    for i in 0..width {
        let t = if width > 1 {
            i as f64 / (width - 1) as f64
        } else {
            0.0
        };
        let base = Color::Rgb(lerp(0, 40, t), lerp(190, 235, t), lerp(255, 120, t));
        let (text, style) = if i < full {
            let bright = i.abs_diff(glint) <= 1;
            let c = if bright {
                Color::Rgb(210, 255, 245)
            } else {
                base
            };
            ("█", Style::default().fg(c))
        } else if i == full && part > 0 {
            (
                EIGHTHS[part],
                Style::default().fg(base).bg(Color::Rgb(45, 50, 58)),
            )
        } else {
            ("█", Style::default().fg(Color::Rgb(45, 50, 58)))
        };
        spans.push(Span::styled(text, style));
    }
    spans
}

/// Two lines: a gauge with the step name, and the stepper with icons.
pub fn header(step: usize, width: u16, tick: usize) -> Vec<Line<'static>> {
    let total = STEPS.len();
    let pulse = tick % 8 < 4;
    let bar_w = (width as usize).saturating_sub(58).clamp(12, 40);
    // Finished steps count fully; the current step counts as half done.
    let fraction = (step as f64 + 0.5) / total as f64;
    let mut gauge = vec![
        Span::styled(
            format!(" {} ", STEP_ICONS[step]),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("Step {} of {total}  ", step + 1),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
    ];
    gauge.extend(smooth_bar(fraction, bar_w, tick));
    gauge.push(Span::styled(
        format!("  {:>3}%  ", (fraction * 100.0).round() as usize),
        Style::default().fg(GOOD).add_modifier(Modifier::BOLD),
    ));
    gauge.push(Span::styled(
        STEPS[step],
        Style::default().add_modifier(Modifier::BOLD),
    ));
    let full: usize = STEPS.iter().map(|n| n.chars().count() + 7).sum();
    let compact = full > usize::from(width).saturating_sub(4);
    let mut stepper = vec![Span::raw(" ")];
    for (i, name) in STEPS.iter().enumerate() {
        if i > 0 {
            stepper.push(Span::styled(" › ", Style::default().fg(DIM)));
        }
        let icon = STEP_ICONS[i];
        let (lead, style) = match i.cmp(&step) {
            std::cmp::Ordering::Less => ("✔ ", Style::default().fg(GOOD)),
            std::cmp::Ordering::Equal => (
                "",
                Style::default()
                    .fg(if pulse { ACCENT } else { Color::White })
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            ),
            std::cmp::Ordering::Greater => ("", Style::default().fg(DIM)),
        };
        let show_name = !compact || i == step;
        let text = if show_name {
            format!("{lead}{icon} {name}")
        } else {
            format!("{lead}{icon}")
        };
        stepper.push(Span::styled(text, style));
    }
    vec![Line::from(gauge), Line::from(stepper)]
}

/// "key action" pairs rendered as keycaps.
pub fn hints(pairs: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, (key, action)) in pairs.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ", Style::default()));
        }
        spans.push(Span::styled(
            format!(" {key} "),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Gray)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {action}"),
            Style::default().fg(Color::Gray),
        ));
    }
    Line::from(spans)
}

/// Colors headings, problem markers and verdict words in plain report text.
pub fn highlight(text: &str) -> Vec<Line<'static>> {
    text.lines().map(highlight_line).collect()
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
        ("Already configured (", Color::Gray),
        ("Not supported (", WARN),
        ("Dangerous", BAD),
    ] {
        if trimmed.starts_with(prefix) {
            return Line::from(Span::styled(
                line.to_owned(),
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
        Style::default().fg(Color::Gray)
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
    fn smooth_bar_fills_proportionally_with_partial_cells() {
        assert_eq!(
            text(&smooth_bar(0.0, 10, 0))
                .chars()
                .filter(|c| *c == '█')
                .count(),
            10,
            "track is drawn"
        );
        let half = smooth_bar(0.5, 10, 0);
        assert_eq!(half.len(), 10);
        let bright = |s: &Span| s.style.fg != Some(Color::Rgb(45, 50, 58));
        assert_eq!(half.iter().filter(|s| bright(s)).count(), 5);
        let part = smooth_bar(0.55, 10, 0);
        assert!(
            text(&part).contains('▌') || text(&part).contains('▍'),
            "a partial cell: {}",
            text(&part)
        );
    }

    #[test]
    fn header_shows_percent_icon_and_stays_compact_on_narrow_terminals() {
        let wide = header(3, 220, 0);
        assert!(
            wide[0]
                .spans
                .iter()
                .any(|s| s.content.contains("Step 4 of 9"))
        );
        assert!(wide[0].spans.iter().any(|s| s.content.contains('%')));
        let wide_text: String = wide[1].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(wide_text.contains("Measure before") && wide_text.contains("Keep or roll back"));
        let narrow: String = header(3, 80, 0)[1]
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(narrow.contains("Plan") && !narrow.contains("Keep or roll back"));
        assert_eq!(STEP_ICONS.len(), STEPS.len());
    }
}
