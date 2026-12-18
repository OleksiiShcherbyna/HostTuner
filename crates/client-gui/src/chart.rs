//! Time graphs drawn here, so that the numbers stand where the lines are: a column of figures
//! at the left that sits exactly on the grid lines, the areas under the curves clipped at
//! the floor (a smooth curve would dip below zero).
use gpui::{AnyElement, IntoElement, ParentElement, PathBuilder, Styled, canvas, div, point, px};
use gpui_component::{h_flex, v_flex};

/// One curve of a graph.
pub struct Line {
    pub values: Vec<f64>,
    pub color: gpui::Hsla,
}

const LABEL_W: f32 = 62.;
/// Half the height of a figure: the grid lines are drawn this far from the edges.
const PAD: f32 = 8.;

/// 1.3 → 2, 37 → 50, 640 → 1000: the next round number above `v`.
pub fn nice(v: f64) -> f64 {
    if v <= 0. {
        return 1.;
    }
    let e = 10f64.powf(v.log10().floor());
    let m = v / e;
    let step = [1., 2., 5., 10.]
        .into_iter()
        .find(|s| m <= *s)
        .unwrap_or(10.);
    step * e
}

/// An area graph. `top` fixes the scale (100 for percent); without it the scale is the next
/// round number above the highest value, at least `floor` (a quiet line is not blown up).
pub fn area(
    theme: &gpui_component::Theme,
    lines: Vec<Line>,
    top: Option<f64>,
    floor: f64,
    format: fn(f64) -> String,
    height: f32,
) -> AnyElement {
    let peak = lines
        .iter()
        .flat_map(|l| l.values.iter().copied())
        .fold(0., f64::max);
    let max = top.unwrap_or_else(|| nice(peak * 1.05).max(floor));
    let (grid, muted) = (theme.border.opacity(0.7), theme.muted_foreground);
    let label = |text: String| {
        div()
            .h(px(PAD * 2.))
            .flex()
            .items_center()
            .justify_end()
            .text_size(px(10.))
            .text_color(muted)
            .child(text)
    };
    h_flex()
        .w_full()
        .h(px(height))
        .gap_2()
        .child(
            v_flex()
                .w(px(LABEL_W))
                .flex_none()
                .h_full()
                .justify_between()
                .child(label(format(max)))
                .child(label(format(max / 2.)))
                .child(label(format(0.))),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let (x0, x1) = (bounds.origin.x, bounds.origin.x + bounds.size.width);
                    let top_y = bounds.origin.y + px(PAD);
                    let floor = bounds.origin.y + bounds.size.height - px(PAD);
                    for k in 0..3 {
                        let y = top_y + (floor - top_y) * (k as f32 / 2.);
                        let mut p = PathBuilder::stroke(px(1.));
                        p.move_to(point(x0, y));
                        p.line_to(point(x1, y));
                        if let Ok(path) = p.build() {
                            window.paint_path(path, grid);
                        }
                    }
                    for line in &lines {
                        let n = line.values.len();
                        if n < 2 {
                            continue;
                        }
                        let at = |i: usize| {
                            let share = (line.values[i] / max).clamp(0., 1.) as f32;
                            point(
                                x0 + (x1 - x0) * (i as f32 / (n - 1) as f32),
                                floor - (floor - top_y) * share,
                            )
                        };
                        let mut fill = PathBuilder::fill();
                        fill.move_to(point(x0, floor));
                        for i in 0..n {
                            fill.line_to(at(i));
                        }
                        fill.line_to(point(x1, floor));
                        fill.close();
                        if let Ok(path) = fill.build() {
                            window.paint_path(
                                path,
                                gpui::linear_gradient(
                                    180.,
                                    gpui::linear_color_stop(line.color.opacity(0.32), 0.),
                                    gpui::linear_color_stop(line.color.opacity(0.02), 1.),
                                ),
                            );
                        }
                        let mut stroke = PathBuilder::stroke(px(1.6));
                        for i in 0..n {
                            if i == 0 {
                                stroke.move_to(at(i));
                            } else {
                                stroke.line_to(at(i));
                            }
                        }
                        if let Ok(path) = stroke.build() {
                            window.paint_path(path, line.color);
                        }
                    }
                },
            )
            .flex_1()
            .h_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::nice;

    #[test]
    fn nice_rounds_up_to_one_two_five() {
        assert_eq!(nice(1.3), 2.);
        assert_eq!(nice(37.), 50.);
        assert_eq!(nice(640.), 1000.);
        assert_eq!(nice(0.), 1.);
        assert_eq!(nice(5.), 5.);
    }
}
