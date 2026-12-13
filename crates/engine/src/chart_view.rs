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

fn row_lines(row: &ChartRow, bar_w: usize) -> Vec<Line<'static>> {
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
        Span::styled(format!("{delta}{}", row.verdict), verdict_style),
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

pub fn lines(data: &ChartData, width: u16) -> Vec<Line<'static>> {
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
        out.extend(row_lines(row, bar_w));
    }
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
