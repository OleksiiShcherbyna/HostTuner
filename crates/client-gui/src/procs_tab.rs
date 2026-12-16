//! What runs on the server and what listens on it.
use crate::{Twc, ui};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{ActiveTheme as _, h_flex};
use serde_json::{Value, json};

impl Twc {
    pub fn processes_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "system",
                    &self.tr("prRefresh"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["system", "proc-stop"]));
        let Some(report) = self.m.result(id, "system").cloned() else {
            return out;
        };
        let line = |border: gpui::Hsla| {
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .py_1()
                .border_b_1()
                .border_color(border.opacity(0.5))
        };
        let cell = |width: f32, text: String| {
            div()
                .w(px(width))
                .flex_none()
                .text_sm()
                .truncate()
                .child(text)
        };
        let border = cx.theme().border;

        // Ports first: a short list, and the one that tells what the outside can reach.
        let ports: Vec<Value> = report["ports"].as_array().cloned().unwrap_or_default();
        let mut rows = Vec::new();
        for p in &ports {
            let open = p["open"] == true;
            rows.push(
                line(border)
                    .child(cell(70., p["port"].to_string()))
                    .child(cell(50., p["protocol"].as_str().unwrap_or("").to_owned()))
                    .child(cell(220., p["address"].as_str().unwrap_or("").to_owned()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(p["process"].as_str().unwrap_or("").to_owned()),
                    )
                    .child(ui::badge(
                        if open { "warn" } else { "good" },
                        self.tr(if open { "prOpen" } else { "prLocal" }),
                    ))
                    .into_any_element(),
            );
        }
        out.push(ui::card(cx, Some(self.tr("prPorts")), rows).into_any_element());

        let processes: Vec<Value> = report["processes"].as_array().cloned().unwrap_or_default();
        let mut rows = vec![
            line(border)
                .child(cell(70., "PID".into()))
                .child(cell(110., self.tr("prUser")))
                .child(cell(70., "CPU".into()))
                .child(cell(90., self.tr("prMemory")))
                .child(div().flex_1().text_sm().child(self.tr("prName")))
                .into_any_element(),
        ];
        for p in &processes {
            let (pid, name) = (
                p["pid"].as_u64().unwrap_or(0),
                p["name"].as_str().unwrap_or("").to_owned(),
            );
            let stop: AnyElement = if p["stoppable"] == true {
                self.ask_button(
                    SharedString::from(format!("stop-{id}-{pid}")).to_string(),
                    self.tr("prStop"),
                    id,
                    "proc-stop",
                    "STOP",
                    json!({"pid": pid, "name": name}),
                    self.trf("prAsk", &[("name", format!("{name} ({pid})"))]),
                    "system",
                    cx,
                )
            } else {
                div().into_any_element()
            };
            rows.push(
                line(border)
                    .child(cell(70., pid.to_string()))
                    .child(cell(110., p["user"].as_str().unwrap_or("").to_owned()))
                    .child(cell(
                        70.,
                        format!("{:.1}%", p["cpu"].as_f64().unwrap_or(0.)),
                    ))
                    .child(cell(
                        90.,
                        format!("{:.0} MB", p["memory"].as_f64().unwrap_or(0.) / 1048576.),
                    ))
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(name))
                    .child(h_flex().w(px(100.)).flex_none().justify_end().child(stop))
                    .into_any_element(),
            );
        }
        out.push(ui::card(cx, Some(self.tr("prTitle")), rows).into_any_element());
        out
    }
}
