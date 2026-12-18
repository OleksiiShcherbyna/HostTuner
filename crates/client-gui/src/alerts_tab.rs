//! Alerts of one server: where to write and what to watch.
use crate::{Twc, ui};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{
    Sizable as _,
    checkbox::Checkbox,
    input::{Input, InputState},
    v_flex,
};
use serde_json::{Value, json};

/// The boxes, in this order: token, chat, e-mail, disk, memory, certificate days, backup days, minutes.
const FIELDS: [(&str, &str, &str); 12] = [
    ("alToken", "telegram_token", ""),
    ("alChat", "telegram_chat", ""),
    ("alEmail", "email", ""),
    ("alDisk", "disk_percent", "90"),
    ("alMemory", "memory_percent", "95"),
    ("alCert", "certificate_days", "14"),
    ("alBackup", "backup_days", "3"),
    ("alMinutes", "minutes", "5"),
    ("alWebhook", "webhook", ""),
    ("alNtfy", "ntfy", ""),
    ("alQuietFrom", "quiet_from", "0"),
    ("alQuietTo", "quiet_to", "0"),
];

pub struct Form {
    inputs: Vec<Entity<InputState>>,
    services: bool,
    logins: bool,
    changes: bool,
    smart: bool,
    /// Whether the boxes were filled from what the server says.
    filled: bool,
}

impl Twc {
    pub fn alerts_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let status = self.m.result(id, "alerts").cloned();
        if !self.alert_forms.contains_key(&id) {
            let inputs = FIELDS
                .iter()
                .map(|(label, key, _)| {
                    let hint = self.tr(label);
                    let masked = matches!(*key, "telegram_token" | "webhook" | "ntfy");
                    cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(masked))
                })
                .collect();
            self.alert_forms.insert(
                id,
                Form {
                    inputs,
                    services: true,
                    logins: true,
                    changes: true,
                    smart: true,
                    filled: false,
                },
            );
        }
        if let Some(status) = &status
            && let Some(form) = self.alert_forms.get_mut(&id)
            && !form.filled
        {
            form.filled = true;
            form.services = status["services"] != false;
            form.logins = status["ssh_logins"] != false;
            form.changes = status["changes"] != false;
            form.smart = status["smart"] != false;
            for (input, (_, key, usual)) in form.inputs.iter().zip(FIELDS) {
                let value = match &status[key] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => usual.to_owned(),
                };
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        let mut out = self.status_for(
            cx,
            id,
            &["alerts", "alerts-set", "alerts-test", "alerts-off"],
        );
        let Some(status) = status else {
            return out;
        };
        let Some(form) = self.alert_forms.get(&id) else {
            return out;
        };
        let on = status["on"] == true;
        let inputs = form.inputs.clone();
        let (services, logins, changes, smart) =
            (form.services, form.logins, form.changes, form.smart);
        let field = |this: &Twc, i: usize, cx: &gpui::App| {
            v_flex()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(ui::muted(cx, this.tr(FIELDS[i].0)))
                .child(Input::new(&inputs[i]).small())
        };
        let destination = vec![
            ui::muted(cx, self.tr("alHow")).into_any_element(),
            ui::row()
                .w_full()
                .child(field(self, 0, cx))
                .child(field(self, 1, cx))
                .into_any_element(),
            ui::row()
                .w_full()
                .child(field(self, 2, cx))
                .child(div().flex_1())
                .into_any_element(),
            ui::row()
                .w_full()
                .child(field(self, 8, cx))
                .child(field(self, 9, cx))
                .into_any_element(),
            ui::muted(cx, self.tr("alChannelsNote")).into_any_element(),
            ui::muted(
                cx,
                self.tr(if status["telegram"] == true {
                    "alTokenKept"
                } else {
                    "alTokenNone"
                }),
            )
            .into_any_element(),
        ];
        out.push(ui::card(cx, Some(self.tr("alWhere")), destination).into_any_element());
        let tick = |key: &'static str, checked: bool, label: String, cx: &mut Context<Self>| {
            ui::row()
                .child(
                    Checkbox::new(SharedString::from(format!("al-{key}-{id}")))
                        .cursor_pointer()
                        .checked(checked)
                        .on_click(cx.listener(move |this, value: &bool, _, cx| {
                            if let Some(form) = this.alert_forms.get_mut(&id) {
                                if key == "services" {
                                    form.services = *value;
                                } else if key == "changes" {
                                    form.changes = *value;
                                } else if key == "smart" {
                                    form.smart = *value;
                                } else {
                                    form.logins = *value;
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(div().text_sm().child(label))
                .into_any_element()
        };
        let numbers = ui::row()
            .w_full()
            .children((3..8).map(|i| field(self, i, cx).max_w(px(220.))))
            .into_any_element();
        let services_box = tick("services", services, self.tr("alServices"), cx);
        let logins_box = tick("logins", logins, self.tr("alLogins"), cx);
        let changes_box = tick("changes", changes, self.tr("alChanges"), cx);
        let smart_box = tick("smart", smart, self.tr("alSmart"), cx);
        out.push(
            ui::card(
                cx,
                Some(self.tr("alWhat")),
                vec![
                    numbers,
                    ui::muted(cx, self.tr("alZero")).into_any_element(),
                    ui::row()
                        .w_full()
                        .child(field(self, 10, cx).max_w(px(220.)))
                        .child(field(self, 11, cx).max_w(px(220.)))
                        .into_any_element(),
                    ui::muted(cx, self.tr("alQuietNote")).into_any_element(),
                    services_box,
                    logins_box,
                    changes_box,
                    smart_box,
                ],
            )
            .into_any_element(),
        );
        let save = crate::ui::pill(SharedString::from(format!("al-save-{id}")))
            .cursor_pointer()
            .outline()
            .label(self.tr(if on { "alSave" } else { "alOn" }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(form) = this.alert_forms.get(&id) else {
                    return;
                };
                let mut params = json!({"services": form.services, "ssh_logins": form.logins, "changes": form.changes, "smart": form.smart});
                for (input, (_, key, _)) in form.inputs.iter().zip(FIELDS) {
                    params[key] = json!(input.read(cx).value().trim());
                }
                // The token is not left in the box.
                if let Some(token) = form.inputs.first().cloned() {
                    token.update(cx, |input, cx| input.set_value("", window, cx));
                }
                let question = this.tr("alAsk");
                this.confirmed(
                    id,
                    "alerts-set",
                    "ALERTS",
                    params,
                    question,
                    "alerts",
                    window,
                    cx,
                );
            }));
        let mut buttons = ui::row().child(save);
        if on {
            buttons = buttons
                .child(self.action_button(
                    cx,
                    id,
                    "alerts-test",
                    &self.tr("alTest"),
                    json!({}),
                    false,
                ))
                .child(self.ask_button(
                    format!("al-off-{id}"),
                    self.tr("alOff"),
                    id,
                    "alerts-off",
                    "ALERTS",
                    json!({}),
                    self.tr("alOffAsk"),
                    "alerts",
                    cx,
                ));
        }
        out.push(ui::muted(cx, self.tr(if on { "alIsOn" } else { "alIsOff" })).into_any_element());
        out.push(buttons.into_any_element());
        out
    }
}
