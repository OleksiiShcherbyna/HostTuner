//! Terminal charts for before/after results: bars, run-spread sparklines and a plain-text variant.
use crate::bench::{ChartData, ChartRow};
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
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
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
        "better" => Color::Green,
        "worse" => Color::Red,
        "no difference" => Color::Gray,
        "baseline" => Color::Cyan,
        _ => Color::Yellow,
    }
}

fn bar_width(width: u16) -> usize {
    (width as usize).saturating_sub(46).clamp(10, 40)
}

fn row_lines(row: &ChartRow, bar_w: usize, icons: bool) -> Vec<Line<'static>> {
    let max = row.before_median.max(row.after_median.unwrap_or(0.0));
    let verdict_style = Style::default()
        .fg(verdict_color(row.verdict))
        .add_modifier(Modifier::BOLD);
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
        Span::styled(
            format!("{} ", row.name),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("({}, {direction})  ", row.unit),
            Style::default().fg(Color::DarkGray),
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
            verdict_style,
        ),
    ])];
    let after_color = match row.verdict {
        "better" => Color::Green,
        "worse" => Color::Red,
        "unconfirmed" => Color::Yellow,
        _ => Color::Blue,
    };
    lines.push(Line::from(vec![
        Span::raw("  before "),
        Span::styled(
            bar(row.before_median, max, bar_w),
            Style::default().fg(Color::Cyan),
        ),
        Span::raw(format!(" {:>10}  ", number(row.before_median))),
        Span::styled(
            spark(&row.before_runs),
            Style::default().fg(Color::DarkGray),
        ),
    ]));
    if let Some(after) = row.after_median {
        lines.push(Line::from(vec![
            Span::raw("  after  "),
            Span::styled(bar(after, max, bar_w), Style::default().fg(after_color)),
            Span::raw(format!(" {:>10}  ", number(after))),
            Span::styled(spark(&row.after_runs), Style::default().fg(Color::DarkGray)),
        ]));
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
                "BEFORE / AFTER  (bar = median of 5 runs, small chart = the 5 individual runs)"
            } else {
                "BASELINE  (bar = median of 5 runs, small chart = the 5 individual runs)"
            },
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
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
        (count("better"), Color::Green, "better"),
        (count("no difference"), Color::Gray, "same"),
        (count("worse"), Color::Red, "worse"),
        (
            data.rows.len() - count("better") - count("no difference") - count("worse"),
            Color::Yellow,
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
            Span::styled("│", Style::default().fg(Color::DarkGray)),
            Span::styled("█".repeat(right), Style::default().fg(color)),
            Span::styled(" ".repeat(half - right), Style::default()),
            Span::styled(
                format!(" {d:+6.1}%"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
        ]));
    }
    out.push(Line::styled(
        format!("scale: full half = ±{SCALE:.0}%; ±3% counts as no difference"),
        Style::default().fg(Color::DarkGray),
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
        assert_eq!(bar(5.0, 10.0, 10), "█████░░░░░");
        assert_eq!(bar(10.0, 10.0, 4), "████");
        assert_eq!(bar(0.0, 0.0, 3), "░░░");
        assert_eq!(bar(f64::NAN, 10.0, 3), "░░░");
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
        assert_eq!(verdict_color("worse"), Color::Red);
        assert_eq!(verdict_color("unconfirmed"), Color::Yellow);
        assert_eq!(verdict_color("better"), Color::Green);
    }
}
