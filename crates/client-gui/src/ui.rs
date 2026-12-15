//! Small pieces the tabs are made of, in the colours of the current theme.
use gpui::{AnyElement, App, Div, ParentElement, SharedString, Styled, div, px, relative};
use gpui_component::{ActiveTheme, StyledExt, h_flex, tag::Tag, v_flex};

pub fn text(cx: &App, value: impl Into<SharedString>) -> Div {
    div().text_color(cx.theme().foreground).child(value.into())
}

pub fn muted(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(value.into())
}

pub fn heading(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .text_base()
        .font_semibold()
        .text_color(cx.theme().foreground)
        .child(value.into())
}

pub fn card(cx: &App, title: Option<String>, children: Vec<AnyElement>) -> Div {
    let mut body = v_flex()
        .w_full()
        .min_w_0()
        .overflow_x_hidden()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().sidebar);
    if let Some(title) = title {
        body = body.child(
            div()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(title),
        );
    }
    body.children(children)
}

/// A short coloured label. `kind` is `good`, `warn`, `serious`, `critical` or empty.
pub fn badge(kind: &str, value: impl Into<SharedString>) -> Tag {
    let tag = match kind {
        "good" => Tag::success(),
        "warn" => Tag::warning(),
        "serious" | "critical" => Tag::danger(),
        _ => Tag::secondary(),
    };
    tag.child(value.into())
}

pub fn banner(cx: &App, value: impl Into<SharedString>, error: bool) -> Div {
    let color = if error {
        cx.theme().danger
    } else {
        cx.theme().warning
    };
    div()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(color)
        .text_sm()
        .text_color(cx.theme().foreground)
        .child(value.into())
}

pub fn pre(cx: &App, value: impl Into<SharedString>) -> Div {
    div()
        .p_2()
        .rounded_md()
        .bg(cx.theme().muted)
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .text_color(cx.theme().foreground)
        .child(value.into())
}

/// A bar `fraction` (0 to 1) of the way across.
pub fn meter(cx: &App, fraction: f32, color: gpui::Hsla) -> Div {
    div()
        .h(px(6.))
        .w_full()
        .rounded_full()
        .bg(cx.theme().muted)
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
    let mut t = v_flex()
        .gap_1()
        .p_3()
        .min_w(px(150.))
        .flex_1()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_2xl()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(value.into()),
        )
        .child(muted(cx, label));
    if let Some((f, color)) = fraction {
        t = t.child(meter(cx, f, color));
    }
    t
}

/// A row of a finding: a mark for its level, the text and a second line.
pub fn finding(
    cx: &App,
    level: &str,
    title: &str,
    detail: Option<String>,
    action: Option<AnyElement>,
) -> Div {
    let (mark, color) = match level {
        "problem" | "critical" => ("!", cx.theme().danger),
        "warn" | "warning" | "serious" => ("▲", cx.theme().warning),
        "ok" => ("✓", cx.theme().success),
        _ => ("i", cx.theme().info),
    };
    let mut text = v_flex()
        .flex_1()
        .min_w_0()
        .child(text(cx, title.to_owned()));
    if let Some(detail) = detail {
        text = text.child(muted(cx, detail));
    }
    let mut row = h_flex()
        .gap_3()
        .items_start()
        .py_1()
        .child(div().w(px(18.)).text_color(color).font_bold().child(mark))
        .child(text);
    if let Some(action) = action {
        row = row.child(div().flex_none().child(action));
    }
    row
}

pub fn row() -> Div {
    h_flex().gap_2().items_center().flex_wrap()
}

/// Key and value lines, as in a table without borders.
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
        let mut d = div().flex_1().min_w_0().px_1().py_1().text_sm().child(text);
        d = if head {
            d.font_semibold().text_color(cx.theme().muted_foreground)
        } else {
            d.text_color(cx.theme().foreground)
        };
        d
    };
    let mut t = v_flex().child(
        h_flex()
            .border_b_1()
            .border_color(cx.theme().border)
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
                .children(row.into_iter().map(|c| cell(cx, c, false))),
        );
    }
    t
}
