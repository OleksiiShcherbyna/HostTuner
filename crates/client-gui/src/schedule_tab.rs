//! Timers and cron jobs: what runs on the server by itself.
use crate::{Twc, ui};
use gpui::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use gpui_component::{
    Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputState},
};
use serde_json::{Value, json};

const ACTIONS: [&str; 6] = [
    "schedule",
    "timer-run",
    "timer-on",
    "timer-off",
    "job-add",
    "job-remove",
];

impl Twc {
    pub fn schedule_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "schedule",
                    &self.tr("scRefresh"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &ACTIONS));
        let Some(report) = self.m.result(id, "schedule").cloned() else {
            return out;
        };
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();

        let mut body = Vec::new();
        let timers = report["timers"].as_array().cloned().unwrap_or_default();
        if timers.is_empty() {
            body.push(ui::muted(cx, self.tr("scNoTimers")).into_any_element());
        }
        for (at, timer) in timers.iter().enumerate() {
            let unit = text(&timer["unit"]);
            let on = timer["enabled"] == true;
            let when = |key: &str, label: &str| {
                let value = text(&timer[key]);
                if value.is_empty() || value == "n/a" {
                    String::new()
                } else {
                    self.trf(label, &[("when", value)])
                }
            };
            let times = [when("next", "scNext"), when("last", "scLast")]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  ");
            let mut row = h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .w(gpui::px(260.))
                        .flex_none()
                        .truncate()
                        .text_sm()
                        .child(unit.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(ui::muted(cx, times)),
                );
            if !on {
                row = row.child(ui::badge("warn", self.tr("scOff")));
            }
            row = row.child(self.ask_button(
                format!("timer-run-{id}-{at}"),
                self.tr("scRun"),
                id,
                "timer-run",
                "RUN",
                json!({"unit": unit}),
                self.trf("scAskRun", &[("unit", unit.clone())]),
                "schedule",
                cx,
            ));
            if timer["kept"] != true {
                let (action, label, ask) = if on {
                    ("timer-off", "scSwitchOff", "scAskOff")
                } else {
                    ("timer-on", "scSwitchOn", "scAskOn")
                };
                row = row.child(self.ask_button(
                    format!("{action}-{id}-{at}"),
                    self.tr(label),
                    id,
                    action,
                    "TIMER",
                    json!({"unit": unit}),
                    self.trf(ask, &[("unit", unit.clone())]),
                    "schedule",
                    cx,
                ));
            }
            body.push(row.into_any_element());
        }
        out.push(ui::card(cx, Some(self.tr("scTimers")), body).into_any_element());

        let mut body = Vec::new();
        let jobs = report["jobs"].as_array().cloned().unwrap_or_default();
        if jobs.is_empty() {
            body.push(ui::muted(cx, self.tr("scNoJobs")).into_any_element());
        }
        for (at, job) in jobs.iter().enumerate() {
            let mut row = h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .w(gpui::px(150.))
                        .flex_none()
                        .truncate()
                        .text_sm()
                        .child(text(&job["schedule"])),
                )
                .child(
                    div()
                        .w(gpui::px(80.))
                        .flex_none()
                        .truncate()
                        .child(ui::muted(cx, text(&job["user"]))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(text(&job["command"])),
                );
            if job["own"] == true {
                let name = text(&job["name"]);
                row = row.child(self.ask_button(
                    format!("job-del-{id}-{at}"),
                    self.tr("scRemove"),
                    id,
                    "job-remove",
                    "JOB",
                    json!({"name": name}),
                    self.trf("scAskRemove", &[("name", name.clone())]),
                    "schedule",
                    cx,
                ));
            }
            body.push(row.into_any_element());
        }
        out.push(ui::card(cx, Some(self.tr("scJobs")), body).into_any_element());

        if !self.job_forms.contains_key(&id) {
            let inputs = ["scName", "scSchedule", "scCommand"].map(|key| {
                let hint = self.tr(key);
                cx.new(|cx| InputState::new(window, cx).placeholder(hint))
            });
            self.job_forms.insert(id, inputs);
        }
        let inputs = self.job_forms[&id].clone();
        let create = ui::button(SharedString::from(format!("job-add-{id}")))
            .primary()
            .label(self.tr("scCreate"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(inputs) = this.job_forms.get(&id) else {
                    return;
                };
                let [name, schedule, command] =
                    inputs.clone().map(|i| i.read(cx).value().trim().to_owned());
                let question = this.trf(
                    "scAskAdd",
                    &[
                        ("name", name.clone()),
                        ("schedule", schedule.clone()),
                        ("command", command.clone()),
                    ],
                );
                this.confirmed(
                    id,
                    "job-add",
                    "JOB",
                    json!({"name": name, "schedule": schedule, "command": command, "user": "root"}),
                    question,
                    "schedule",
                    window,
                    cx,
                );
            }));
        let mut body: Vec<AnyElement> = inputs
            .iter()
            .map(|input| {
                div()
                    .w_full()
                    .child(Input::new(input).small())
                    .into_any_element()
            })
            .collect();
        body.push(ui::row().child(create).into_any_element());
        out.push(ui::card(cx, Some(self.tr("scAdd")), body).into_any_element());
        out
    }
}
