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

/// Two lines: "Step N of 9 · name" with a progress bar, and the colored stepper.
pub fn header(step: usize, width: u16, tick: usize) -> Vec<Line<'static>> {
    let total = STEPS.len();
    let pulse = tick % 8 < 4;
    let mut stepper = Vec::new();
    for (i, name) in STEPS.iter().enumerate() {
        let (mark, style) = match i.cmp(&step) {
            std::cmp::Ordering::Less => ("✓", Style::default().fg(GOOD)),
            std::cmp::Ordering::Equal => (
                if pulse { "●" } else { "◉" },
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            std::cmp::Ordering::Greater => ("○", Style::default().fg(DIM)),
        };
        if i > 0 {
            stepper.push(Span::styled(" › ", Style::default().fg(DIM)));
        }
        stepper.push(Span::styled(format!("{mark} {name}"), style));
    }
    let full: usize = STEPS.iter().map(|n| n.chars().count() + 5).sum();
    if full > usize::from(width).saturating_sub(2) {
        // Narrow terminal: dots for all steps, names only for the previous, current and next.
        stepper.clear();
        for (i, name) in STEPS.iter().enumerate() {
            let near = i + 1 >= step && i <= step + 1;
            let (mark, style) = match i.cmp(&step) {
                std::cmp::Ordering::Less => ("✓", Style::default().fg(GOOD)),
                std::cmp::Ordering::Equal => (
                    "●",
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                std::cmp::Ordering::Greater => ("○", Style::default().fg(DIM)),
            };
            let text = if near {
                format!("{mark} {name}")
            } else {
                mark.to_owned()
            };
            if i > 0 {
                stepper.push(Span::styled(" ", Style::default().fg(DIM)));
            }
            stepper.push(Span::styled(text, style));
        }
    }
    let mut gauge = vec![Span::styled(
        format!("Step {} of {total}  ", step + 1),
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )];
    for i in 0..total {
        let (glyph, style) = match i.cmp(&step) {
            std::cmp::Ordering::Less => ("▰", Style::default().fg(GOOD)),
            std::cmp::Ordering::Equal => (
                if pulse { "▰" } else { "▱" },
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            std::cmp::Ordering::Greater => ("▱", Style::default().fg(DIM)),
        };
        gauge.push(Span::styled(glyph, style));
    }
    gauge.push(Span::styled(
        format!("  {}%  ", step * 100 / total),
        Style::default().fg(GOOD).add_modifier(Modifier::BOLD),
    ));
    gauge.push(Span::styled(
        STEPS[step],
        Style::default().add_modifier(Modifier::BOLD),
    ));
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
