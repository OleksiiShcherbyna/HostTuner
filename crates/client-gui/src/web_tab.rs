//! The websites of the server and their certificates.
use crate::{Twc, ui};
use gpui::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputState},
};
use serde_json::{Value, json};

impl Twc {
    pub fn web_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            ui::row()
                .child(self.action_button(cx, id, "web", &self.tr("wbRefresh"), json!({}), false))
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["web", "cert-renew", "site-add", "site-remove"]));
        let Some(report) = self.m.result(id, "web").cloned() else {
            return out;
        };
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();

        let mut body = Vec::new();
        let certs = report["certs"].as_array().cloned().unwrap_or_default();
        if certs.is_empty() {
            body.push(ui::muted(cx, self.tr("wbNoCerts")).into_any_element());
        }
        for cert in &certs {
            let name = text(&cert["name"]);
            let days = cert["days_left"].as_i64().unwrap_or(0);
            let kind = match days {
                ..=7 => "bad",
                8..=30 => "warn",
                _ => "good",
            };
            let mut row = h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(name.clone()),
                )
                .child(ui::badge(
                    kind,
                    self.trf("wbDays", &[("n", days.to_string())]),
                ));
            for (force, label, ask) in [
                (false, "wbRenew", "wbAskRenew"),
                (true, "wbForce", "wbAskForce"),
            ] {
                let question = self.trf(ask, &[("name", name.clone())]);
                row = row.child(self.ask_button(
                    format!("renew-{force}-{id}-{name}"),
                    self.tr(label),
                    id,
                    "cert-renew",
                    "RENEW",
                    json!({"name": name, "force": force}),
                    question,
                    "web",
                    cx,
                ));
            }
            body.push(row.into_any_element());
        }
        if report["certbot"] == true {
            let on = report["auto_renew"] == true;
            body.push(
                ui::muted(cx, self.tr(if on { "wbAuto" } else { "wbNoAuto" })).into_any_element(),
            );
        }
        out.push(ui::card(cx, Some(self.tr("wbCerts")), body).into_any_element());

        let mut body = Vec::new();
        let sites = report["sites"].as_array().cloned().unwrap_or_default();
        if sites.is_empty() {
            body.push(ui::muted(cx, self.tr("wbNoSites")).into_any_element());
        }
        for (at, site) in sites.iter().enumerate() {
            let domains: Vec<String> = site["domains"]
                .as_array()
                .map(|a| a.iter().map(text).collect())
                .unwrap_or_default();
            let mut row = h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(ui::icon("globe", 14., cx.theme().muted_foreground))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(domains.join(", ")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(ui::muted(cx, text(&site["target"]))),
                )
                .child(ui::muted(cx, text(&site["server"])))
                .child(if site["https"] == true {
                    ui::badge("good", "https".to_owned())
                } else {
                    ui::badge("warn", "http".to_owned())
                });
            if site["own"] == true
                && let Some(domain) = domains.first()
            {
                let question = self.trf("wbAskRemove", &[("domain", domain.clone())]);
                row = row.child(self.ask_button(
                    format!("site-del-{id}-{at}"),
                    self.tr("wbRemove"),
                    id,
                    "site-remove",
                    "SITE",
                    json!({"domain": domain}),
                    question,
                    "web",
                    cx,
                ));
            }
            body.push(row.into_any_element());
        }
        out.push(ui::card(cx, Some(self.tr("wbSites")), body).into_any_element());

        if report["nginx"] != true {
            out.push(ui::muted(cx, self.tr("wbNeedNginx")).into_any_element());
            return out;
        }
        if !self.web_forms.contains_key(&id) {
            let inputs = ["wbDomain", "wbTo", "wbEmail"].map(|key| {
                let hint = self.tr(key);
                cx.new(|cx| InputState::new(window, cx).placeholder(hint))
            });
            self.web_forms.insert(id, inputs);
        }
        let inputs = self.web_forms[&id].clone();
        let create = ui::button(SharedString::from(format!("site-add-{id}")))
            .primary()
            .label(self.tr("wbCreate"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(inputs) = this.web_forms.get(&id) else {
                    return;
                };
                let [domain, to, email] =
                    inputs.clone().map(|i| i.read(cx).value().trim().to_owned());
                let question = this.trf(
                    "wbAskAdd",
                    &[("domain", domain.clone()), ("to", to.clone())],
                );
                this.confirmed(
                    id,
                    "site-add",
                    "SITE",
                    json!({"domain": domain, "to": to, "email": email}),
                    question,
                    "web",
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
        body.push(ui::muted(cx, self.tr("wbTerms")).into_any_element());
        body.push(ui::row().child(create).into_any_element());
        out.push(ui::card(cx, Some(self.tr("wbAdd")), body).into_any_element());
        out
    }
}
