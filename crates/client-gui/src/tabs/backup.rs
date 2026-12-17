use super::*;

impl Twc {
    /// Run something that needs no word, then read the backups again.
    pub(crate) fn backup_now(
        &mut self,
        id: u64,
        action: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then: Cont = Box::new(move |twc, jobs, window, cx| {
            if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                twc.toast(NotificationType::Success, outcome(job), window, cx);
            }
            twc.act(id, "backup", json!({}), window, cx);
        });
        self.run(action, &[id], json!({}), &[], window, cx, Some(then));
    }

    /// Where else the archives go, and the databases with them. Saving sets the whole backup up
    /// with the folders given.
    pub(crate) fn backup_copy_card(
        &mut self,
        id: u64,
        status: &Value,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.backup_forms.contains_key(&id) {
            let hint = "ssh://user@host/folder   s3://endpoint/bucket/folder?region=…";
            let to = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            let keys = self.tr("bkKeys");
            let secret = cx.new(|cx| InputState::new(window, cx).placeholder(keys).masked(true));
            let current = s(status, "to");
            to.update(cx, |input, cx| input.set_value(current, window, cx));
            let databases = status["databases"] == true || s(status, "to").is_empty();
            self.backup_forms.insert(id, (to, secret, databases));
        }
        let (to, secret, databases) = self.backup_forms[&id].clone();
        let keep = status["keep"].as_u64().unwrap_or(7);
        let tick = self.checkbox(format!("bk-db-{id}"), databases, cx, move |this, _| {
            if let Some(form) = this.backup_forms.get_mut(&id) {
                form.2 = !form.2;
            }
        });
        let typed = to.read(cx).value().trim().to_owned();
        let save = ui::button(SharedString::from(format!("bk-setup-{id}")))
            .primary()
            .label(self.tr(if strings(&status["paths"]).is_empty() {
                "bkSetup"
            } else {
                "bkSave"
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some((to, secret, databases)) = this.backup_forms.get(&id).cloned() else {
                    return;
                };
                let params = json!({
                    "paths": paths, "keep": keep, "databases": databases,
                    "to": to.read(cx).value().trim(),
                    "secret": secret.read(cx).value().trim(),
                });
                // The keys are not left in the box.
                secret.update(cx, |input, cx| input.set_value("", window, cx));
                let question = this.trf("bkAsk", &[("list", paths.join(", "))]);
                this.confirmed(
                    id,
                    "backup-setup",
                    "BACKUP",
                    params,
                    question,
                    "backup",
                    window,
                    cx,
                );
            }));
        let mut body = vec![
            ui::muted(cx, self.tr("bkCopyHow")).into_any_element(),
            div()
                .w_full()
                .child(Input::new(&to).small())
                .into_any_element(),
        ];
        if typed.starts_with("s3://") {
            body.push(
                div()
                    .w_full()
                    .child(Input::new(&secret).small())
                    .into_any_element(),
            );
        }
        body.push(
            ui::row()
                .child(tick)
                .child(div().text_sm().child(self.tr("bkDatabases")))
                .into_any_element(),
        );
        let public = s(status, "public_key");
        if !public.is_empty() {
            body.push(ui::muted(cx, self.tr("bkKeyHow")).into_any_element());
            body.push(ui::pre(cx, public).into_any_element());
        }
        let sent = s(status, "sent");
        if !s(status, "to").is_empty() {
            let text = if sent.is_empty() {
                self.tr("bkNotSent")
            } else {
                self.trf("bkSent", &[("name", sent)])
            };
            body.push(ui::muted(cx, text).into_any_element());
        }
        body.push(ui::row().child(save).into_any_element());
        ui::card(cx, Some(self.tr("bkCopy")), body).into_any_element()
    }

    /// The archives with where they are kept, what they weigh, and a way to unpack or delete each.
    fn backup_archives_card(
        &mut self,
        id: u64,
        status: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let dir = s(status, "dir");
        let archives = list(&status["archives"]);
        let unpacked = list(&status["unpacked"]);
        let total: u64 = archives
            .iter()
            .chain(unpacked.iter())
            .map(|a| a["bytes"].as_u64().unwrap_or(0))
            .sum();
        let head = |this: &Self, cx: &mut Context<Self>| {
            h_flex()
                .w_full()
                .gap_3()
                .px_2()
                .pb_1()
                .border_b_1()
                .border_color(cx.theme().border.opacity(0.6))
                .child(div().w(px(16.)).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(this.tr("bkColName")),
                )
                .child(
                    div()
                        .w(px(170.))
                        .flex_none()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(this.tr("bkColDate")),
                )
                .child(
                    div()
                        .w(px(80.))
                        .flex_none()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(this.tr("bkColSize")),
                )
                .child(div().w(px(220.)).flex_none())
        };
        let mut body = vec![
            ui::row()
                .gap_2()
                .child(ui::icon("hard-drive", 15., theme.muted_foreground))
                .child(div().text_sm().child(self.tr("bkWhere")))
                .child(ui::chip(theme.primary, dir.clone()))
                .child(ui::muted(
                    cx,
                    self.trf(
                        "bkTotal",
                        &[
                            ("n", (archives.len() + unpacked.len()).to_string()),
                            ("size", human(total)),
                        ],
                    ),
                ))
                .into_any_element(),
        ];
        if archives.is_empty() && unpacked.is_empty() {
            body.push(ui::muted(cx, self.tr("bkNone")).into_any_element());
            return ui::card(cx, Some(self.tr("bkArchives")), body).into_any_element();
        }
        body.push(head(self, cx).into_any_element());
        for (is_archive, items) in [(true, archives), (false, unpacked)] {
            for a in items {
                let name = s(&a, "name");
                let mut row = h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|d| d.bg(theme.list_hover))
                    .child(div().w(px(16.)).flex_none().child(ui::icon(
                        if is_archive { "inbox" } else { "folder-open" },
                        14.,
                        theme.muted_foreground,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .w(px(170.))
                            .flex_none()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(stamp(a["time"].as_u64().unwrap_or(0))),
                    )
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(human(a["bytes"].as_u64().unwrap_or(0))),
                    );
                let mut buttons = h_flex().w(px(220.)).flex_none().gap_1().justify_end();
                if is_archive {
                    buttons = buttons.child(self.ask_button(
                        format!("bk-restore-{id}-{name}"),
                        self.tr("bkRestore"),
                        id,
                        "backup-restore",
                        "RESTORE",
                        json!({"name": name}),
                        self.trf("bkAskRestore", &[("name", name.clone())]),
                        "backup",
                        cx,
                    ));
                }
                buttons = buttons.child(self.ask_danger(
                    format!("bk-delete-{id}-{name}"),
                    self.tr("bkDelete"),
                    id,
                    "backup-delete",
                    "DELETE",
                    json!({"name": name}),
                    self.trf(
                        if is_archive {
                            "bkAskDelete"
                        } else {
                            "bkAskDeleteFolder"
                        },
                        &[("name", name.clone()), ("dir", dir.clone())],
                    ),
                    "backup",
                    cx,
                ));
                row = row.child(buttons);
                body.push(row.into_any_element());
            }
        }
        ui::card(cx, Some(self.tr("bkArchives")), body).into_any_element()
    }

    pub(crate) fn backup_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "backup", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &[
                "backup",
                "backup-setup",
                "backup-run",
                "backup-verify",
                "backup-restore",
                "backup-delete",
                "backup-off",
            ],
        ));
        let Some(status) = self.m.result(id, "backup").cloned() else {
            return out;
        };
        if s(&status, "to").is_empty() {
            out.push(ui::banner(cx, self.tr("bkWarn"), false).into_any_element());
        }
        let paths = strings(&status["paths"]);
        if paths.is_empty() {
            // /etc and /home are ticked at the start; a tick that differs is kept in `open`.
            let mut chosen = Vec::new();
            let mut body = Vec::new();
            for (folder, usual) in [
                ("/etc", true),
                ("/home", true),
                ("/srv", false),
                ("/opt", false),
                ("/var/www", false),
                ("/root", false),
            ] {
                let flip = format!("bk-flip-{id}-{folder}");
                let on = usual != self.open.contains(&flip);
                if on {
                    chosen.push(folder.to_owned());
                }
                let tick = self.checkbox(format!("bk-{id}-{folder}"), on, cx, move |this, _| {
                    if !this.open.remove(&flip) {
                        this.open.insert(flip.clone());
                    }
                });
                body.push(ui::row().child(tick).child(folder).into_any_element());
            }
            out.push(ui::card(cx, Some(self.tr("bkFolders")), body).into_any_element());
            if !chosen.is_empty() {
                out.push(self.backup_copy_card(id, &status, chosen, window, cx));
            }
        } else {
            let good = cx.theme().success;
            let run = ui::button(SharedString::from(format!("bk-run-{id}")))
                .primary()
                .label(self.tr("bkRun"))
                .loading(self.m.is_busy(id, "backup-run"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.backup_now(id, "backup-run", window, cx)
                }));
            let verify = ui::button(SharedString::from(format!("bk-verify-{id}")))
                .label(self.tr("bkVerify"))
                .loading(self.m.is_busy(id, "backup-verify"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.backup_now(id, "backup-verify", window, cx)
                }));
            let off = self.ask_button(
                format!("bk-off-{id}"),
                self.tr("bkOff"),
                id,
                "backup-off",
                "BACKUP",
                json!({}),
                self.tr("bkAskOff"),
                "backup",
                cx,
            );
            let body = vec![
                ui::callout(cx, good, self.trf("bkOn", &[("list", paths.join(", "))]))
                    .into_any_element(),
                ui::muted(
                    cx,
                    self.trf("bkNext", &[("when", plain_time(&s(&status, "next")))]),
                )
                .into_any_element(),
                ui::row()
                    .child(run)
                    .child(verify)
                    .child(off)
                    .into_any_element(),
            ];
            out.push(ui::card(cx, None, body).into_any_element());
            out.push(self.backup_copy_card(id, &status, paths, window, cx));
        }
        out.push(self.backup_archives_card(id, &status, cx));
        out
    }
}

/// `Fri 2026-12-18 03:41:01 UTC` of systemd as `2026-12-18 03:41 UTC`: no English weekday, no
/// seconds. Anything else is shown as it came.
fn plain_time(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [_day, date, time, zone] = words[..] else {
        return text.to_owned();
    };
    let time = time.rsplit_once(':').map_or(time, |(t, _)| t);
    format!("{date} {time} {zone}")
}
