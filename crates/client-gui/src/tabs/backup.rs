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
                ui::muted(cx, self.trf("bkNext", &[("when", s(&status, "next"))]))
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
        let archives = list(&status["archives"]);
        let mut body = Vec::new();
        if archives.is_empty() {
            body.push(ui::muted(cx, self.tr("bkNone")).into_any_element());
        }
        for a in archives {
            let name = s(&a, "name");
            let question = self.trf("bkAskRestore", &[("name", name.clone())]);
            let button = self.ask_button(
                format!("bk-restore-{id}-{name}"),
                self.tr("bkRestore"),
                id,
                "backup-restore",
                "RESTORE",
                json!({"name": name}),
                question,
                "backup",
                cx,
            );
            body.push(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(ui::icon("archive", 14., cx.theme().muted_foreground))
                    .child(div().flex_1().text_sm().child(name))
                    .child(ui::muted(cx, stamp(a["time"].as_u64().unwrap_or(0))))
                    .child(ui::muted(cx, human(a["bytes"].as_u64().unwrap_or(0))))
                    .child(div().flex_none().child(button))
                    .into_any_element(),
            );
        }
        out.push(ui::card(cx, Some(self.tr("bkArchives")), body).into_any_element());
        out
    }
}
