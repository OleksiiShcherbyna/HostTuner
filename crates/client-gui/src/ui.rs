//! Small pieces the tabs are made of, in the colours of the current theme.
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, ParentElement, PathBuilder,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled, canvas, div, point, px,
    relative,
};
use gpui_component::{
    ActiveTheme, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement,
    tag::Tag,
    v_flex,
};
use std::sync::atomic::{AtomicBool, Ordering};
use tw_client::digest::{Kind, classify};
use tw_client::loglevel::Level;

/// A button that is as wide as its label, wherever it stands. In a column a plain button
/// would stretch across the whole window.
/// Every button of the program starts here: a contour pill, as in the reference picture.
pub fn pill(id: impl Into<ElementId>) -> Button {
    Button::new(id).rounded(px(14.))
}

/// The one size of an icon-only button in the side panel and the toolbars: a 28 px square.
pub const ICON_BUTTON: f32 = 28.;

/// An icon-only button, always the same size, with its hint. `on` draws it as switched on.
pub fn icon_button(
    cx: &App,
    id: impl Into<ElementId>,
    name: &str,
    tip: impl Into<SharedString>,
    on: bool,
) -> Button {
    let theme = cx.theme();
    pill(id)
        .cursor_pointer()
        .ghost()
        .w(px(ICON_BUTTON))
        .h(px(ICON_BUTTON))
        .rounded(px(ICON_BUTTON / 2.))
        .when(on, |b| b.bg(theme.primary.opacity(0.18)))
        .icon(icon(
            name,
            15.,
            if on {
                theme.primary
            } else {
                theme.muted_foreground
            },
        ))
        .tooltip(tip)
}

/// A small fact for a card: an icon and a figure on a soft ground of one colour. All of them
/// have the same height, so that a row of them stays one row.
pub fn stat(name: &str, color: gpui::Hsla, text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    h_flex()
        .h(px(20.))
        .px(px(7.))
        .gap(px(4.))
        .items_center()
        .rounded_full()
        .bg(color.opacity(0.14))
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color)
        .child(icon(name, 12., color))
        .when(!text.is_empty(), |d| d.child(text))
}

/// The one look of a chosen row, wherever there is a list to choose from: a tinted ground and
/// an outline in the accent colour; a row not chosen has an invisible outline of the same
/// width, so nothing moves, and a faint ground under the pointer.
pub fn selectable<E: Styled + gpui::StatefulInteractiveElement>(
    row: E,
    on: bool,
    theme: &gpui_component::Theme,
    resting: bool,
) -> E {
    let row = row.border_1();
    if on {
        row.bg(theme.primary.opacity(0.16))
            .border_color(theme.primary.opacity(0.6))
    } else {
        let row = row.border_color(gpui::transparent_black());
        let row = if resting {
            row.bg(theme.foreground.opacity(0.03))
        } else {
            row
        };
        row.hover(|d| d.bg(theme.foreground.opacity(0.07)))
    }
}

/// Spacing of the pages, in pixels: one place to make the program looser or tighter.
pub const PAGE_X: f32 = 16.;
pub const PAGE_Y: f32 = 12.;
pub const PAGE_GAP: f32 = 12.;
pub const CARD_PAD: f32 = 12.;
pub const CARD_GAP: f32 = 8.;

/// A small clickable label: a pill that lights under the pointer and says what a click does.
pub fn chip_button(
    cx: &App,
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tip: impl Into<SharedString>,
    color: gpui::Hsla,
) -> Stateful<Div> {
    let _ = cx;
    let tip: SharedString = tip.into();
    div()
        .id(id)
        .h(px(22.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(color.opacity(0.25))
        .bg(color.opacity(0.08))
        .text_size(px(11.5))
        .text_color(color)
        .cursor_pointer()
        .hover(|d| d.bg(color.opacity(0.2)).border_color(color.opacity(0.6)))
        .tooltip(move |window, cx| {
            gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(text.into())
}

pub fn button(id: impl Into<ElementId>) -> Button {
    pill(id).cursor_pointer().small().self_start()
}

pub fn text(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_color(cx.theme().foreground)
        .child(value.into())
}

pub fn muted(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(value.into())
}

pub fn heading(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .text_base()
        .font_weight(gpui::FontWeight::NORMAL)
        .text_color(cx.theme().foreground)
        .child(value.into())
}

/// The title of a page: large and light, the quiet line of facts under it.
pub fn page_title(cx: &App, title: impl Into<SharedString>, note: impl Into<SharedString>) -> Div {
    v_flex()
        .gap_1()
        .child(
            div()
                .text_size(px(30.))
                .font_weight(gpui::FontWeight::THIN)
                .text_color(cx.theme().foreground)
                .child(title.into()),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(note.into()),
        )
}

/// A small caps label above a group of things.
pub fn label(cx: &App, value: impl Into<SharedString>) -> Div {
    let value: SharedString = value.into();
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(value.to_uppercase())
}

/// A field label: small, bold, as written.
pub fn label_case(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(value.into())
}

/// An icon from the bundled set, by file name without `.svg`.
pub fn icon(name: &str, size: f32, color: gpui::Hsla) -> gpui_component::Icon {
    gpui_component::Icon::empty()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .text_color(color)
}

/// An icon on a soft square of its own colour.
pub fn icon_tile(name: &str, color: gpui::Hsla, size: f32) -> Div {
    let mut soft = color;
    soft.a = 0.16;
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.28))
        .bg(soft)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, size * 0.52, color))
}

pub fn card(cx: &App, title: Option<String>, children: Vec<AnyElement>) -> Div {
    let mut body = v_flex()
        .w_full()
        .min_w_0()
        .overflow_x_hidden()
        .gap(px(CARD_GAP))
        .p(px(CARD_PAD))
        .rounded_lg()
        .bg(cx.theme().foreground.opacity(0.03));
    if let Some(title) = title {
        body = body.child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .child(title.to_uppercase()),
        );
    }
    body.children(children)
}

/// Set with the theme: badges are built without access to it.
pub static LIGHT: AtomicBool = AtomicBool::new(false);

/// A short coloured label. `kind` is `good`, `warn`, `serious`, `critical` or empty.
pub fn badge(kind: &str, value: impl Into<SharedString>) -> Tag {
    // The theme's own yellow tag puts orange text on yellow, which cannot be read. Here the
    // text takes the colour and only a faint ground is behind it. The colours suit a dark
    // ground; on a light one they are darkened.
    let color: gpui::Hsla = match kind {
        "good" => gpui::rgb(0x86efac).into(),
        "warn" => gpui::rgb(0xfde68a).into(),
        "serious" | "critical" => gpui::rgb(0xfca5a5).into(),
        _ => gpui::rgb(0xcbd5e1).into(),
    };
    let color = if LIGHT.load(Ordering::Relaxed) {
        gpui::Hsla { l: 0.3, ..color }
    } else {
        color
    };
    Tag::custom(color.opacity(0.14), color, color.opacity(0.35)).child(value.into())
}

/// A warning or an error in a soft coloured box.
pub fn banner(cx: &App, value: impl Into<SharedString>, error: bool) -> Div {
    let color = if error {
        cx.theme().danger
    } else {
        cx.theme().warning
    };
    callout(cx, color, value)
}

/// A message in a soft box of its colour with a small icon at its start: no bar at the edge.
pub fn callout(cx: &App, color: gpui::Hsla, value: impl Into<SharedString>) -> Div {
    let theme = cx.theme();
    let glyph = if color == theme.danger {
        "circle-alert"
    } else if color == theme.warning {
        "triangle-alert"
    } else if color == theme.success {
        "circle-check"
    } else {
        "info"
    };
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .items_start()
        .px_3()
        .py_2p5()
        .rounded_lg()
        .bg(color.opacity(0.07))
        .child(div().flex_none().pt(px(2.)).child(icon(glyph, 15., color)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(theme.foreground)
                .child(value.into()),
        )
}

fn color_of(cx: &App, kind: Option<Kind>) -> gpui::Hsla {
    match kind {
        Some(Kind::Error) => cx.theme().danger,
        Some(Kind::Warn) => cx.theme().warning,
        Some(Kind::Good) => cx.theme().success,
        Some(Kind::Note) => cx.theme().primary,
        None => cx.theme().muted_foreground,
    }
}

/// A log or a preview: monospace, one line each, the lines that matter in colour. It scrolls
/// inside its own box so that a long log does not push the rest of the page away.
/// Lines of a log: trouble is red, what is worth a look is yellow.
pub fn log(cx: &App, text: &str) -> Div {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .p_2()
        .rounded_lg()
        .bg(theme.muted)
        .text_xs()
        .font_family(theme.mono_font_family.clone())
        .children(text.lines().map(|line| {
            let color = match tw_client::loglevel::level(line) {
                Level::Bad => Some(theme.danger),
                Level::Warn => Some(theme.warning),
                Level::Plain => None,
            };
            let row = div()
                .w_full()
                .px_1p5()
                .rounded_sm()
                .child(SharedString::from(line.to_owned()));
            match color {
                Some(color) => {
                    let mut ground = color;
                    ground.a = 0.14;
                    row.bg(ground).text_color(color)
                }
                None => row,
            }
        }))
}

pub fn pre(
    cx: &App,
    value: impl Into<SharedString>,
) -> gpui_component::scroll::Scrollable<Stateful<Div>> {
    let value: SharedString = value.into();
    let mut hash = 0u64;
    for b in value.bytes().take(256) {
        hash = hash.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    let lines = value.lines().count();
    v_flex()
        .id(("log", hash ^ value.len() as u64))
        .w_full()
        .min_w_0()
        .max_h(px(320.))
        .overflow_y_scrollbar()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .children(value.lines().take(2000).map(|line| {
            let kind = classify(line);
            div()
                // Lines keep their height: the box scrolls instead of squeezing them.
                .flex_none()
                .min_h(px(16.))
                .text_color(match kind {
                    Some(_) => color_of(cx, kind),
                    None => cx.theme().foreground.opacity(0.78),
                })
                .when_some(kind.filter(|k| *k != Kind::Note), |d, _| {
                    d.font_weight(gpui::FontWeight::MEDIUM)
                })
                .child(line.to_owned())
        }))
        .when(lines > 2000, |d| {
            d.child(muted(cx, format!("… +{}", lines - 2000)))
        })
}

/// A bar `fraction` (0 to 1) of the way across.
pub fn meter(cx: &App, fraction: f32, color: gpui::Hsla) -> Div {
    div()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(cx.theme().border)
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0.01, 1.0)))
                .rounded_full()
                .bg(color),
        )
}

pub fn tile(
    cx: &App,
    value: impl Into<SharedString>,
    label: impl Into<SharedString>,
    fraction: Option<(f32, gpui::Hsla)>,
) -> Div {
    // A figure with a share is a ring, as everywhere else; a bare one is a thin light figure.
    if let Some((share, color)) = fraction {
        return gauge(cx, label, value, "", share, color);
    }
    v_flex()
        .gap_1()
        .px_4()
        .py_3()
        .min_w(px(140.))
        .flex_1()
        .rounded_lg()
        .bg(cx.theme().foreground.opacity(0.03))
        .child(
            div()
                .text_2xl()
                .font_weight(gpui::FontWeight::LIGHT)
                .text_color(cx.theme().foreground)
                .child(value.into()),
        )
        .child(muted(cx, label).text_xs())
}

/// Rows of a name, a thin bar and a figure, as the list under the graph of the reference.
pub fn bars(cx: &App, rows: Vec<(String, f32, String, gpui::Hsla)>) -> Div {
    v_flex()
        .gap_2()
        .children(rows.into_iter().map(|(name, share, value, color)| {
            h_flex()
                .gap_4()
                .items_center()
                .child(
                    div()
                        .w(px(150.))
                        .flex_none()
                        .truncate()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(name),
                )
                .child(div().flex_1().child(meter(cx, share, color)))
                .child(
                    div()
                        .w(px(80.))
                        .flex_none()
                        .text_right()
                        .text_sm()
                        .text_color(cx.theme().foreground)
                        .child(value),
                )
        }))
}

/// A row of a finding: a coloured mark for its level, the text and a second line.
pub fn finding(
    cx: &App,
    level: &str,
    title: &str,
    detail: Option<String>,
    action: Option<AnyElement>,
) -> Div {
    let color = match level {
        "problem" | "critical" => cx.theme().danger,
        "warn" | "warning" | "serious" => cx.theme().warning,
        "ok" => cx.theme().success,
        _ => cx.theme().info,
    };
    let mut text = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(text(cx, title.to_owned()).text_sm());
    if let Some(detail) = detail.filter(|d| !d.is_empty()) {
        text = text.child(muted(cx, detail).text_xs());
    }
    let mut row = h_flex()
        .w_full()
        .gap_3()
        .items_start()
        .px_3()
        .py_2()
        .rounded_lg()
        .hover(|d| d.bg(cx.theme().list_hover))
        .child(
            div()
                .mt(px(6.))
                .size(px(7.))
                .flex_none()
                .rounded_full()
                .bg(color),
        )
        .child(text);
    if let Some(action) = action {
        row = row.child(div().flex_none().child(action));
    }
    row
}

pub fn row() -> Div {
    h_flex().gap_2().items_center().flex_wrap()
}

/// Numbered steps in a line: the finished ones ticked, the current one lit.
pub fn stepper(cx: &App, labels: Vec<String>, current: usize) -> Div {
    let last = labels.len().saturating_sub(1);
    h_flex()
        .w_full()
        .items_center()
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            let done = i < current;
            let now = i == current;
            let color = if done {
                cx.theme().success
            } else if now {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            };
            h_flex()
                .gap_2()
                .items_center()
                .when(i < last, |d| d.flex_1())
                .child(
                    div()
                        .size(px(20.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .border_1()
                        .border_color(color)
                        .bg(if now { color } else { color.opacity(0.0) })
                        .text_color(if now {
                            cx.theme().primary_foreground
                        } else {
                            color
                        })
                        .child(if done {
                            "✓".to_owned()
                        } else {
                            (i + 1).to_string()
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .flex_none()
                        .text_color(if now {
                            cx.theme().foreground
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(label),
                )
                .when(i < last, |d| {
                    d.child(div().flex_1().h(px(1.)).mx_2().bg(cx.theme().border))
                })
        }))
}

/// A small coloured fact: a figure and its name.
pub fn chip(color: gpui::Hsla, value: impl Into<SharedString>) -> Div {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(color.opacity(0.14))
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color)
        .child(value.into())
}

pub fn pairs(cx: &App, rows: Vec<(String, String)>) -> Div {
    v_flex().gap_1().children(rows.into_iter().map(|(k, v)| {
        h_flex()
            .gap_3()
            .child(
                div()
                    .w(px(120.))
                    .flex_none()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(k),
            )
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .flex_1()
                    .min_w_0()
                    .text_color(cx.theme().foreground)
                    .child(if v.is_empty() { "—".to_owned() } else { v }),
            )
    }))
}

/// A table of text: the first row is the header, the columns share the width.
pub fn table(cx: &App, header: Vec<String>, rows: Vec<Vec<String>>) -> Div {
    let cell = |cx: &App, text: String, head: bool| {
        let d = div().flex_1().min_w_0().px_2().py_1p5().text_sm();
        if head {
            d.text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .child(text.to_uppercase())
        } else {
            d.text_color(cx.theme().foreground).child(text)
        }
    };
    let mut t = v_flex().child(
        h_flex()
            .border_b_1()
            .border_color(cx.theme().border.opacity(0.8))
            .children(header.into_iter().map(|h| cell(cx, h, true))),
    );
    // Long tables build only the rows in view; short ones may wrap their text.
    const LONG: usize = 30;
    const ROW: f32 = 26.;
    if rows.len() > LONG {
        let rows = std::sync::Arc::new(rows);
        let count = rows.len();
        let list = gpui::uniform_list("table-rows", count, {
            let rows = rows.clone();
            move |range: std::ops::Range<usize>, _: &mut gpui::Window, cx: &mut App| {
                range
                    .map(|i| {
                        h_flex().h(px(ROW)).items_center().children(
                            rows[i]
                                .iter()
                                .map(|c| cell(cx, c.clone(), false).truncate()),
                        )
                    })
                    .collect()
            }
        })
        .h(px(ROW * 14.));
        return t.child(list);
    }
    for row in rows {
        t = t.child(
            h_flex()
                .items_start()
                .border_b_1()
                .border_color(cx.theme().border.opacity(0.35))
                .children(row.into_iter().map(|c| cell(cx, c, false))),
        );
    }
    t
}

/// A thin line between the parts of a card.
pub fn divider(cx: &App) -> Div {
    div().w_full().h(px(1.)).bg(cx.theme().border.opacity(0.6))
}

/// A small heading of a part inside a card.
pub fn section(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .pt_1()
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(value.into().to_uppercase())
}

/// A ring `share` (0 to 1) of the way round, the figure in its middle.
pub fn ring(cx: &App, share: f32, value: impl Into<SharedString>, color: gpui::Hsla) -> Div {
    let track = cx.theme().border;
    let size = 92.;
    let share = share.clamp(0.0, 1.0);
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let c = bounds.center();
                    let r = f32::from(bounds.size.width) / 2. - 4.;
                    let arc = |from: f32,
                               to: f32,
                               width: f32,
                               color: gpui::Hsla,
                               w: &mut gpui::Window| {
                        let steps = (((to - from) * 90.) as usize).max(2);
                        let mut p = PathBuilder::stroke(px(width));
                        for i in 0..=steps {
                            let a = (from + (to - from) * i as f32 / steps as f32)
                                * std::f32::consts::TAU
                                - std::f32::consts::FRAC_PI_2;
                            let pt = point(c.x + px(r * a.cos()), c.y + px(r * a.sin()));
                            if i == 0 {
                                p.move_to(pt);
                            } else {
                                p.line_to(pt);
                            }
                        }
                        if let Ok(path) = p.build() {
                            w.paint_path(path, color);
                        }
                    };
                    arc(0., 1., 1.5, track, window);
                    if share > 0.003 {
                        arc(0., share, 4., color, window);
                    }
                },
            )
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(22.))
                .font_weight(gpui::FontWeight::LIGHT)
                .text_color(cx.theme().foreground)
                .child(value.into()),
        )
}

/// A figure for the top of a page: a ring with the value, the name and a note beside it.
pub fn gauge(
    cx: &App,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    note: impl Into<SharedString>,
    share: f32,
    color: gpui::Hsla,
) -> Div {
    let theme = cx.theme();
    h_flex()
        .flex_1()
        .min_w(px(210.))
        .gap_4()
        .items_center()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(theme.border.opacity(0.55))
        .bg(theme.sidebar)
        .child(ring(cx, share, value, color))
        .child(
            v_flex()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(label.into().to_uppercase()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(note.into()),
                ),
        )
}
