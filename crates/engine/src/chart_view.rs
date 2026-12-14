//! Terminal charts for before/after results: bars, run-spread sparklines and a plain-text variant.
use crate::bench::{ChartData, ChartRow};
use crate::tui_theme::{ACCENT, ACCENT2, BAD, DIM, GOOD, MUTED, TRACK, WARN};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub fn bar(value: f64, max: f64, width: usize) -> String {
    let filled = if max > 0.0 && value.is_finite() {
        ((value / max).clamp(0.0, 1.0) * width as f64).round() as usize
    } else {
        0
    };
    format!("{}{}", "━".repeat(filled), "─".repeat(width - filled))
}

/// Sparkline of the individual runs, scaled between their own minimum and maximum.
pub fn spark(values: &[f64]) -> String {
    if values.is_empty() {
        return String::new();
    }
    let (min, max) = values
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    values
        .iter()
        .map(|v| {
            if (max - min).abs() < f64::EPSILON {
                SPARK[3]
            } else {
                SPARK[(((v - min) / (max - min)) * 7.0).round() as usize]
            }
        })
        .collect()
}

pub fn number(value: f64) -> String {
    if value >= 100.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

pub fn verdict_color(verdict: &str) -> Color {
    match verdict {
        "better" => GOOD,
        "worse" => BAD,
        "no difference" => MUTED,
        "baseline" => ACCENT2,
        _ => WARN,
    }
}

fn bar_width(width: u16) -> usize {
    (width as usize).saturating_sub(46).clamp(10, 40)
}

/// A smooth horizontal bar with half-cell precision.
fn line_bar(value: f64, max: f64, width: usize, color: Color) -> Vec<Span<'static>> {
    let halves = if max > 0.0 && value.is_finite() {
        ((value / max).clamp(0.0, 1.0) * width as f64 * 2.0).round() as usize
    } else {
        0
    };
    let full = halves / 2;
    let half = if halves % 2 == 1 { "╸" } else { "" };
    let used = full + halves % 2;
    vec![
        Span::styled(
            format!("{}{half}", "━".repeat(full)),
            Style::default().fg(color),
        ),
        Span::styled(
            "─".repeat(width.saturating_sub(used)),
            Style::default().fg(TRACK),
        ),
    ]
}

/// Where the single runs fell on a scale shared by both series: overlap means noise.
fn dots(runs: &[f64], low: f64, high: f64, width: usize, color: Color) -> Vec<Span<'static>> {
    let mut cells = vec![false; width];
    for v in runs.iter().filter(|v| v.is_finite()) {
        let at = if high > low {
            (v - low) / (high - low)
        } else {
            0.5
        };
        cells[(at.clamp(0.0, 1.0) * (width - 1) as f64).round() as usize] = true;
    }
    cells
        .into_iter()
        .map(|hit| {
            if hit {
                Span::styled("●", Style::default().fg(color))
            } else {
                Span::styled("┄", Style::default().fg(TRACK))
            }
        })
        .collect()
}

fn row_lines(row: &ChartRow, bar_w: usize, icons: bool) -> Vec<Line<'static>> {
    let max = row.before_median.max(row.after_median.unwrap_or(0.0));
    let color = verdict_color(row.verdict);
    let delta = row
        .delta_pct
        .map(|d| format!("{d:+.1}%  "))
        .unwrap_or_default();
    let direction = if row.lower_is_better {
        "lower is better"
    } else {
        "higher is better"
    };
    let mut lines = vec![Line::from(vec![
        Span::styled("▍ ", Style::default().fg(color)),
        Span::styled(
            format!("{} ", row.name),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("({}, {direction})  ", row.unit),
            Style::default().fg(DIM),
        ),
        Span::styled(
            format!(
                "{}{delta}{}",
                if icons {
                    verdict_icon(row.verdict)
                } else {
                    String::new()
                },
                row.verdict
            ),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ])];
    let after_color = match row.verdict {
        "better" => GOOD,
        "worse" => BAD,
        "unconfirmed" => WARN,
        _ => ACCENT,
    };
    let runs = row.before_runs.iter().chain(&row.after_runs);
    let (low, high) = runs.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let series = |label: &'static str, median: f64, color: Color| {
        let mut spans = vec![Span::styled(label, Style::default().fg(MUTED))];
        spans.extend(line_bar(median, max, bar_w, color));
        spans.push(Span::styled(
            format!(" {:>10}", number(median)),
            Style::default().add_modifier(Modifier::BOLD),
        ));
        Line::from(spans)
    };
    let spread = |runs: &[f64], color: Color| {
        let mut spans = vec![Span::styled("    runs ", Style::default().fg(DIM))];
        spans.extend(dots(runs, low, high, bar_w, color));
        spans.push(Span::raw("  "));
        spans.push(Span::styled(spark(runs), Style::default().fg(color)));
        Line::from(spans)
    };
    lines.push(series("  before ", row.before_median, ACCENT2));
    lines.push(spread(&row.before_runs, ACCENT2));
    if let Some(after) = row.after_median {
        lines.push(series("  after  ", after, after_color));
        lines.push(spread(&row.after_runs, after_color));
    }
    lines.push(Line::raw(""));
    lines
}

fn verdict_icon(verdict: &str) -> String {
    use crate::tui_theme::glyph;
    let g = match verdict {
        "better" => glyph::ok(),
        "worse" => glyph::bad(),
        "no difference" => glyph::flat(),
        _ => glyph::warn(),
    };
    format!("{g} ")
}

pub fn lines(data: &ChartData, width: u16) -> Vec<Line<'static>> {
    lines_with(data, width, false)
}

/// `icons` adds a status glyph before each verdict; the plain text variant keeps it off.
pub fn lines_with(data: &ChartData, width: u16, icons: bool) -> Vec<Line<'static>> {
    let bar_w = bar_width(width);
    let mut out = vec![
        Line::styled(
            if data.has_after {
                "BEFORE / AFTER  (bar = median, dots = the 5 runs on one scale)"
            } else {
                "BASELINE  (bar = median, dots = the 5 runs on one scale)"
            },
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
    ];
    for row in &data.rows {
        out.extend(row_lines(row, bar_w, icons));
    }
    out
}

fn short(name: &str, width: usize) -> String {
    let n: Vec<char> = name.chars().collect();
    if n.len() <= width {
        format!("{name:<width$}")
    } else {
        format!("{}…", n[..width - 1].iter().collect::<String>())
    }
}

/// One stacked bar: how many metrics got better, stayed the same, got worse or are unconfirmed.
pub fn summary_line(data: &ChartData, width: u16) -> Line<'static> {
    let count = |v: &str| data.rows.iter().filter(|r| r.verdict == v).count();
    let parts = [
        (count("better"), GOOD, "better"),
        (count("no difference"), MUTED, "same"),
        (count("worse"), BAD, "worse"),
        (
            data.rows.len() - count("better") - count("no difference") - count("worse"),
            WARN,
            "unconfirmed",
        ),
    ];
    let total = data.rows.len().max(1);
    let room = (width as usize).saturating_sub(2).clamp(10, 60);
    let mut spans = Vec::new();
    let mut used = 0;
    for (i, (n, color, _)) in parts.iter().enumerate() {
        let w = if i == parts.len() - 1 {
            room - used
        } else {
            (n * room + total / 2) / total
        };
        let w = w.min(room - used);
        used += w;
        spans.push(Span::styled("█".repeat(w), Style::default().fg(*color)));
    }
    spans.push(Span::raw("  "));
    for (n, color, label) in parts.iter().filter(|p| p.0 > 0) {
        spans.push(Span::styled(
            format!("{n} {label}  "),
            Style::default().fg(*color).add_modifier(Modifier::BOLD),
        ));
    }
    Line::from(spans)
}

/// Diverging bars: each metric's change in percent, to the left when it fell and to the right when it rose.
/// The color says whether that change is good, bad or inside the "no difference" band.
pub fn change_lines(data: &ChartData, width: u16) -> Vec<Line<'static>> {
    const SCALE: f64 = 40.0; // percent that fills one half
    let name_w = 18usize;
    let half = ((width as usize).saturating_sub(name_w + 12) / 2).clamp(5, 20);
    let mut out = vec![summary_line(data, width), Line::raw("")];
    for row in &data.rows {
        let Some(d) = row.delta_pct else { continue };
        let cells = ((d.abs() / SCALE).clamp(0.0, 1.0) * half as f64)
            .round()
            .max(if d.abs() > 0.05 { 1.0 } else { 0.0 }) as usize;
        let color = verdict_color(row.verdict);
        let (left, right) = if d < 0.0 { (cells, 0) } else { (0, cells) };
        out.push(Line::from(vec![
            Span::raw(short(&row.name, name_w)),
            Span::raw(" "),
            Span::styled(" ".repeat(half - left), Style::default()),
            Span::styled("█".repeat(left), Style::default().fg(color)),
            Span::styled("│", Style::default().fg(DIM)),
            Span::styled("█".repeat(right), Style::default().fg(color)),
            Span::styled(" ".repeat(half - right), Style::default()),
            Span::styled(
                format!(" {d:+6.1}%"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
        ]));
    }
    out.push(Line::styled(
        format!(
            "{}{:>half$} ┴ {:<half$}",
            " ".repeat(name_w + 1),
            "fell ◂",
            "▸ rose"
        ),
        Style::default().fg(DIM),
    ));
    out.push(Line::styled(
        format!("scale: full half = ±{SCALE:.0}%; ±3% counts as no difference"),
        Style::default().fg(DIM),
    ));
    out
}

/// Same charts without colors, for `tw run` and logs.
pub fn plain(data: &ChartData) -> String {
    lines(data, 80)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(before: f64, after: Option<f64>, verdict: &'static str) -> ChartRow {
        ChartRow {
            name: "CPU".into(),
            unit: "operations/s".into(),
            lower_is_better: false,
            before_median: before,
            after_median: after,
            before_runs: vec![1.0, 2.0, 3.0, 2.0, 1.0],
            after_runs: vec![2.0, 3.0, 4.0, 3.0, 2.0],
            delta_pct: after.map(|a| (a - before) / before * 100.0),
            verdict,
        }
    }

    #[test]
    fn bars_scale_to_the_larger_value() {
        assert_eq!(bar(5.0, 10.0, 10), "━━━━━─────");
        assert_eq!(bar(10.0, 10.0, 4), "━━━━");
        assert_eq!(bar(0.0, 0.0, 3), "───");
        assert_eq!(bar(f64::NAN, 10.0, 3), "───");
    }

    #[test]
    fn sparkline_uses_full_range_and_handles_flat_data() {
        let s = spark(&[1.0, 2.0, 3.0]);
        assert_eq!(s.chars().next(), Some('▁'));
        assert_eq!(s.chars().last(), Some('█'));
        assert_eq!(spark(&[5.0, 5.0]).chars().count(), 2);
        assert!(spark(&[]).is_empty());
    }

    #[test]
    fn plain_text_shows_both_bars_delta_and_verdict() {
        let data = ChartData {
            rows: vec![row(100.0, Some(120.0), "better")],
            issues: vec![],
            has_after: true,
        };
        let text = plain(&data);
        assert!(text.contains("BEFORE / AFTER"));
        assert!(text.contains("before ") && text.contains("after  "));
        assert!(text.contains("+20.0%  better"));
        assert!(text.contains("higher is better"));
    }

    #[test]
    fn change_diagram_points_left_for_a_fall_and_right_for_a_rise() {
        let data = ChartData {
            rows: vec![
                row(100.0, Some(80.0), "worse"),
                row(100.0, Some(130.0), "better"),
                row(100.0, Some(100.5), "no difference"),
            ],
            issues: vec![],
            has_after: true,
        };
        let text: Vec<String> = change_lines(&data, 70)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        let fall = text.iter().find(|l| l.contains("-20.0%")).unwrap();
        let rise = text.iter().find(|l| l.contains("+30.0%")).unwrap();
        let (fall_bar, rise_bar) = (fall.find('█').unwrap(), rise.find('█').unwrap());
        assert!(fall_bar < fall.find('│').unwrap() && rise_bar > rise.find('│').unwrap());
        assert!(
            text[0].contains("1 better")
                && text[0].contains("1 worse")
                && text[0].contains("1 same")
        );
        assert!(text.last().unwrap().contains("±3%"));
    }

    #[test]
    fn baseline_view_has_no_after_line() {
        let data = ChartData {
            rows: vec![row(100.0, None, "baseline")],
            issues: vec![],
            has_after: false,
        };
        let text = plain(&data);
        assert!(text.contains("BASELINE"));
        assert!(!text.contains("after  "));
    }

    #[test]
    fn unconfirmed_and_worse_use_warning_colors() {
        assert_eq!(verdict_color("worse"), BAD);
        assert_eq!(verdict_color("unconfirmed"), WARN);
        assert_eq!(verdict_color("better"), GOOD);
    }
}
