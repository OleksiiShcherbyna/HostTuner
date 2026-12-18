use super::*;

impl Twc {
    /// PostgreSQL and MySQL/MariaDB: running, version, connections and the size of each database.
    fn databases_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("dbNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "dbs", &self.tr("f2bLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["dbs"]));
        if let Some(r) = self.m.result(id, "dbs").cloned() {
            let servers = list(&r["servers"]);
            if servers.is_empty() {
                body.push(ui::muted(cx, self.tr("dbNone")).into_any_element());
            }
            for srv in servers {
                let running = srv["running"] == true;
                let name = if s(&srv, "kind") == "postgresql" {
                    "PostgreSQL"
                } else {
                    "MySQL / MariaDB"
                };
                let mut head = ui::row()
                    .child(div().font_weight(gpui::FontWeight::MEDIUM).child(name))
                    .child(ui::chip(
                        if running {
                            theme.success
                        } else {
                            theme.warning
                        },
                        self.tr(if running { "f2bRunning" } else { "f2bStopped" }),
                    ));
                if let (Some(c), Some(m)) =
                    (srv["connections"].as_u64(), srv["max_connections"].as_u64())
                {
                    head = head.child(ui::chip(
                        if c * 10 >= m * 8 {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        },
                        self.trf("dbConns", &[("c", c.to_string()), ("m", m.to_string())]),
                    ));
                }
                body.push(head.into_any_element());
                body.push(
                    ui::muted(cx, s(&srv, "version"))
                        .text_xs()
                        .into_any_element(),
                );
                if !s(&srv, "note").is_empty() {
                    body.push(ui::banner(cx, s(&srv, "note"), false).into_any_element());
                }
                let dbs = list(&srv["databases"]);
                let top = dbs
                    .iter()
                    .filter_map(|d| d["bytes"].as_u64())
                    .max()
                    .unwrap_or(1)
                    .max(1);
                if !dbs.is_empty() {
                    body.push(
                        ui::bars(
                            cx,
                            dbs.iter()
                                .map(|d| {
                                    let bytes = d["bytes"].as_u64().unwrap_or(0);
                                    (
                                        s(d, "name"),
                                        bytes as f32 / top as f32,
                                        human(bytes),
                                        theme.primary,
                                    )
                                })
                                .collect(),
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        ui::card(cx, Some(self.tr("dbTitle")), body).into_any_element()
    }

    pub(crate) fn services_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "services", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(cx, id, &["services", "restart"]));
        out.push(self.health_card(id, cx));
        out.push(self.databases_card(id, cx));
        out.push(self.all_services_card(id, cx));
        let Some(result) = self.m.result(id, "services").cloned() else {
            return out;
        };
        if let Some(error) = result["error"].as_str() {
            out.push(
                ui::banner(
                    cx,
                    format!("{} {error}", self.tr("needrestartMissing")),
                    false,
                )
                .into_any_element(),
            );
            return out;
        }
        let services = list(&result["services"]);
        if services.is_empty() {
            out.push(
                ui::card(
                    cx,
                    None,
                    vec![ui::muted(cx, self.tr("noServices")).into_any_element()],
                )
                .into_any_element(),
            );
            return out;
        }
        let ticked = self.m.form(id).services.clone();
        let chosen: Vec<String> = services
            .iter()
            .map(|x| s(x, "name"))
            .filter(|n| ticked.contains(n))
            .collect();
        let rows: Vec<AnyElement> = services
            .iter()
            .map(|x| {
                let name = s(x, "name");
                let may = x["may_restart"] == true;
                let n = name.clone();
                ui::row()
                    .child(
                        self.checkbox(
                            format!("svc-{id}-{name}"),
                            ticked.contains(&name),
                            cx,
                            move |this, on| {
                                let f = this.m.form(id);
                                if on {
                                    f.services.insert(n.clone());
                                } else {
                                    f.services.remove(&n);
                                }
                            },
                        )
                        .disabled(!may),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(name),
                    )
                    .when(!may, |d| d.child(ui::muted(cx, self.tr("notRestartable"))))
                    .into_any_element()
            })
            .collect();
        let pick = chosen.clone();
        out.push(
            ui::card(
                cx,
                Some(self.tr("services")),
                vec![
                    v_flex().gap_1().children(rows).into_any_element(),
                    div()
                        .child(
                            ui::button(SharedString::from(format!("restart-{id}")))
                                .outline()
                                .label(self.tr("restart"))
                                .disabled(chosen.is_empty())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.restart_services(id, pick.clone(), window, cx)
                                })),
                        )
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        );
        // What cannot be restarted alone restarts with the server.
        if services.iter().any(|x| x["may_restart"] != true) {
            out.push(
                ui::row()
                    .child(self.reboot_button(id, "services", cx))
                    .into_any_element(),
            );
        }
        out
    }

    pub(crate) fn restart_services(
        &mut self,
        id: u64,
        services: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = vec![
            Block::Pre(services.join("\n")),
            Block::Text(self.tr("restartWarn")),
        ];
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                twc.m.form(id).services.clear();
                twc.act(id, "services", json!({}), window, cx);
            });
            twc.run(
                "restart",
                &[id],
                json!({"services": services}),
                &words,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(&["RESTART"], blocks, &[id], true, done, window, cx);
    }

    pub(crate) fn all_services_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("svNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "svc-list", &self.tr("svLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(
            cx,
            id,
            &[
                "svc-list",
                "svc-log",
                "svc-start",
                "svc-stop",
                "svc-restart",
                "svc-enable",
                "svc-disable",
            ],
        ));
        let Some(services) = self.m.result(id, "svc-list").map(list) else {
            return ui::card(cx, Some(self.tr("svTitle")), body).into_any_element();
        };
        // The filter is kept as one of two marks in `open`; none means the running ones.
        let all = format!("sv-all-{id}");
        let failed = format!("sv-failed-{id}");
        let mode = if self.open.contains(&all) {
            "all"
        } else if self.open.contains(&failed) {
            "failed"
        } else {
            "running"
        };
        let mut filters = ui::row().gap_1();
        for (wanted, label) in [
            ("running", "svRunning"),
            ("failed", "svFailed"),
            ("all", "svAll"),
        ] {
            let (all, failed) = (all.clone(), failed.clone());
            let mut button = ui::button(SharedString::from(format!("sv-{wanted}-{id}")))
                .label(self.tr(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open.remove(&all);
                    this.open.remove(&failed);
                    if wanted == "all" {
                        this.open.insert(all.clone());
                    } else if wanted == "failed" {
                        this.open.insert(failed.clone());
                    }
                    cx.notify();
                }));
            if wanted == mode {
                button = button.outline();
            }
            filters = filters.child(button);
        }
        body.push(filters.into_any_element());
        let shown: Vec<&Value> = services
            .iter()
            .filter(|v| match mode {
                "running" => v["sub"] == "running",
                "failed" => v["state"] == "failed",
                _ => true,
            })
            .collect();
        if shown.is_empty() {
            body.push(ui::muted(cx, self.tr("svNone")).into_any_element());
        }
        let log_of = self.shown_log.get(&id).cloned().unwrap_or_default();
        let mut rows: Vec<AnyElement> = Vec::new();
        for v in shown {
            let name = s(v, "name");
            let active = v["state"] == "active";
            let (kind, state) = match (v["state"].as_str(), v["sub"].as_str()) {
                (Some("failed"), _) => ("serious", "svStFailed"),
                (_, Some("running")) => ("good", "svStRunning"),
                (Some("active"), _) => ("good", "svStDone"),
                _ => ("plain", "svStStopped"),
            };
            let mut actions: Vec<(&'static str, &'static str, &'static str)> = Vec::new();
            if v["controllable"] == true {
                if active {
                    actions.push(("svc-restart", "RESTART", "hlRestart"));
                    if v["stoppable"] == true {
                        actions.push(("svc-stop", "STOP", "svStop"));
                    }
                } else {
                    actions.push(("svc-start", "START", "svStart"));
                }
                if v["boot"] == "disabled" {
                    actions.push(("svc-enable", "ENABLE", "svEnable"));
                } else if v["boot"] == "enabled" && v["stoppable"] == true {
                    actions.push(("svc-disable", "DISABLE", "svDisable"));
                }
            }
            let mut columns: [Option<AnyElement>; 3] = [None, None, None];
            for (action, word, label) in actions {
                let label = self.tr(label);
                let column = match action {
                    "svc-restart" | "svc-start" => 0,
                    "svc-stop" => 1,
                    _ => 2,
                };
                let button = self.ask_button(
                    format!("{action}-{id}-{name}"),
                    label.clone(),
                    id,
                    action,
                    word,
                    json!({"name": name}),
                    format!("{label}: {name}"),
                    "svc-list",
                    cx,
                );
                columns[column] = Some(button.into_any_element());
            }
            // A button keeps to the top of what holds it, so each sits in a box of its own,
            // and the box is what the row centres.
            let mut buttons = ui::row().gap_1().flex_none().flex_nowrap();
            for (width, button) in [112., 100., 128.].into_iter().zip(columns) {
                buttons = buttons.child(h_flex().w(px(width)).justify_center().children(button));
            }
            let target = name.clone();
            let log_button = ui::button(SharedString::from(format!("sv-log-{id}-{name}")))
                .ghost()
                .label(self.tr(if log_of == name { "dkHide" } else { "svLog" }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.shown_log.get(&id) == Some(&target) {
                        this.shown_log.remove(&id);
                        cx.notify();
                    } else {
                        this.shown_log.insert(id, target.clone());
                        this.act(id, "svc-log", json!({"name": target}), window, cx);
                    }
                }));
            let mut row = v_flex().w_full().gap_1().py_1().child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(
                        h_flex()
                            .w(px(84.))
                            .flex_none()
                            .child(ui::badge(kind, self.tr(state))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(name.clone()))
                            .child(ui::muted(cx, s(v, "about")).text_xs().truncate()),
                    )
                    .child(buttons)
                    .child(
                        h_flex()
                            .w(px(60.))
                            .flex_none()
                            .justify_center()
                            .child(log_button),
                    ),
            );
            if log_of == name
                && let Some(text) = self
                    .m
                    .result(id, "svc-log")
                    .and_then(|r| r["text"].as_str())
            {
                row = row.child(ui::log(cx, text));
            }
            rows.push(row.into_any_element());
        }
        if !rows.is_empty() {
            body.push(
                div()
                    .w_full()
                    .max_h(px(480.))
                    .overflow_y_scrollbar()
                    .child(v_flex().w_full().gap_1().pr_4().children(rows))
                    .into_any_element(),
            );
        }
        ui::card(cx, Some(self.tr("svTitle")), body).into_any_element()
    }

    /// The boxes of the people card: name, key, passphrase, folder, owner, group.
    pub(crate) fn people_inputs(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Entity<InputState>> {
        if let Some(inputs) = self.people_inputs.get(&id) {
            return inputs.clone();
        }
        let inputs: Vec<Entity<InputState>> = [
            "ppName", "ppKey", "ppPhrase", "ppFolder", "ppOwner", "ppGroup",
        ]
        .into_iter()
        .map(|hint| {
            let hint = self.tr(hint);
            let masked = hint == self.tr("ppPhrase");
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(masked))
        })
        .collect();
        self.people_inputs.insert(id, inputs.clone());
        inputs
    }

    pub(crate) fn people_cards(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let inputs = self.people_inputs(id, window, cx);
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("ppNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "accounts", &self.tr("load"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(
            cx,
            id,
            &[
                "accounts",
                "account-add",
                "account-key",
                "account-group",
                "account-lock",
            ],
        ));
        if let Some(found) = self.m.result(id, "accounts").cloned() {
            let groups = strings(&found["groups"]);
            for u in list(&found["users"]) {
                let name = s(&u, "name");
                let root = u["uid"] == 0;
                let mine = strings(&u["groups"]);
                let locked = u["locked"] == true;
                let mut row = ui::row()
                    .child(
                        div()
                            .min_w(px(110.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(name.clone()),
                    )
                    .child(ui::muted(
                        cx,
                        self.trf(
                            "accKeys",
                            &[("n", u["keys"].as_u64().unwrap_or(0).to_string())],
                        ),
                    ));
                if locked {
                    row = row.child(ui::badge("serious", self.tr("ppLocked")));
                }
                if !root {
                    // A group the person is in is bright; pressing it takes them out.
                    for group in &groups {
                        let member = mine.contains(group);
                        let question = self.trf(
                            if member { "ppAskOut" } else { "ppAskIn" },
                            &[("name", name.clone()), ("group", group.clone())],
                        );
                        let mut button =
                            ui::button(SharedString::from(format!("pp-g-{id}-{name}-{group}")))
                                .label(group.clone());
                        button = if member {
                            button.outline()
                        } else {
                            button.ghost()
                        };
                        let params = json!({"name": name, "group": group, "remove": member});
                        row =
                            row.child(button.on_click(cx.listener(move |this, _, window, cx| {
                                this.confirmed(
                                    id,
                                    "account-group",
                                    "CHANGE",
                                    params.clone(),
                                    question.clone(),
                                    "accounts",
                                    window,
                                    cx,
                                )
                            })));
                    }
                    let (word, label) = if locked {
                        ("UNLOCK", "ppUnlock")
                    } else {
                        ("LOCK", "ppLock")
                    };
                    let label = self.tr(label);
                    row = row.child(self.ask_button(
                        format!("pp-lock-{id}-{name}"),
                        label.clone(),
                        id,
                        "account-lock",
                        word,
                        json!({"name": name, "unlock": locked}),
                        format!("{label}: {name}"),
                        "accounts",
                        cx,
                    ));
                }
                body.push(v_flex().w_full().py_1().child(row).into_any_element());
            }
        }
        let mut out = vec![ui::card(cx, Some(self.tr("ppTitle")), body).into_any_element()];

        // A new person, or one more key. The key is pasted, or made here.
        let sudo = format!("pp-sudo-{id}");
        let with_sudo = self.open.contains(&sudo);
        let tick = {
            let sudo = sudo.clone();
            self.checkbox(
                format!("pp-sudo-box-{id}"),
                with_sudo,
                cx,
                move |this, on| {
                    if on {
                        this.open.insert(sudo.clone());
                    } else {
                        this.open.remove(&sudo);
                    }
                },
            )
        };
        let (name_box, key_box, phrase_box) =
            (inputs[0].clone(), inputs[1].clone(), inputs[2].clone());
        let generate = {
            let (name_box, key_box, phrase_box) =
                (name_box.clone(), key_box.clone(), phrase_box.clone());
            ui::button(SharedString::from(format!("pp-gen-{id}")))
                .label(self.tr("ppGenerate"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let name = name_box.read(cx).value().trim().to_owned();
                    let phrase = phrase_box.read(cx).value().to_string();
                    let dir = tw_client::ssh::home().join(".ssh");
                    match tw_client::keys::generate(&dir, &name, &phrase) {
                        Ok((path, public)) => {
                            key_box.update(cx, |input, cx| input.set_value(public, window, cx));
                            let text = this.trf("ppMade", &[("path", path.display().to_string())]);
                            this.toast(NotificationType::Success, text, window, cx);
                        }
                        Err(e) => this.error(e, window, cx),
                    }
                }))
        };
        let send = |this: &Self, action: &'static str, label: &str, cx: &mut Context<Self>| {
            let (name_box, key_box) = (name_box.clone(), key_box.clone());
            ui::button(SharedString::from(format!("pp-{action}-{id}")))
                .label(this.tr(label))
                .loading(this.m.is_busy(id, action))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let name = name_box.read(cx).value().trim().to_owned();
                    let key = key_box.read(cx).value().trim().to_owned();
                    if name.is_empty() || key.is_empty() {
                        let text = this.tr("ppNeed");
                        return this.error(text, window, cx);
                    }
                    let sudo = action == "account-add" && with_sudo;
                    let mut question = this.trf(
                        if action == "account-add" {
                            "ppAskAdd"
                        } else {
                            "ppAskKey"
                        },
                        &[("name", name.clone())],
                    );
                    if sudo {
                        question.push('\n');
                        question.push_str(&this.tr("ppAskSudo"));
                    }
                    let params = json!({"name": name, "key": key, "sudo": sudo});
                    this.confirmed(id, action, "ADD", params, question, "accounts", window, cx)
                }))
        };
        let add = send(self, "account-add", "ppAdd", cx).outline();
        let add_key = send(self, "account-key", "ppAddKey", cx);
        let body = vec![
            ui::muted(cx, self.tr("ppNewNote")).into_any_element(),
            Input::new(&name_box).small().into_any_element(),
            Input::new(&key_box).small().into_any_element(),
            ui::row()
                .child(div().w(px(260.)).child(Input::new(&phrase_box).small()))
                .child(generate)
                .into_any_element(),
            ui::row()
                .child(tick)
                .child(div().text_sm().child(self.tr("ppSudo")))
                .into_any_element(),
            ui::row().child(add).child(add_key).into_any_element(),
        ];
        out.push(ui::card(cx, Some(self.tr("ppNew")), body).into_any_element());

        // Who may read and write a folder.
        let (folder_box, owner_box, group_box) =
            (inputs[3].clone(), inputs[4].clone(), inputs[5].clone());
        let mut buttons = ui::row();
        for (access, label) in [
            ("private", "ppPrivate"),
            ("team", "ppTeam"),
            ("public", "ppPublic"),
        ] {
            let (folder_box, owner_box, group_box) =
                (folder_box.clone(), owner_box.clone(), group_box.clone());
            buttons = buttons.child(
                ui::button(SharedString::from(format!("pp-{access}-{id}")))
                    .label(self.tr(label))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let path = folder_box.read(cx).value().trim().to_owned();
                        let owner = owner_box.read(cx).value().trim().to_owned();
                        let mut group = group_box.read(cx).value().trim().to_owned();
                        if group.is_empty() {
                            group = owner.clone();
                        }
                        if path.is_empty() || owner.is_empty() {
                            let text = this.tr("ppNeedFolder");
                            return this.error(text, window, cx);
                        }
                        let question = this.trf(
                            "ppAskPerms",
                            &[
                                ("path", path.clone()),
                                ("who", format!("{owner}:{group}")),
                                ("access", this.tr(label)),
                            ],
                        );
                        let params = json!({
                            "path": path, "owner": owner, "group": group, "access": access
                        });
                        this.confirmed(
                            id,
                            "account-perms",
                            "CHANGE",
                            params,
                            question,
                            "accounts",
                            window,
                            cx,
                        )
                    })),
            );
        }
        let mut body = vec![
            ui::muted(cx, self.tr("ppPermsNote")).into_any_element(),
            Input::new(&folder_box).small().into_any_element(),
            ui::row()
                .child(div().w(px(200.)).child(Input::new(&owner_box).small()))
                .child(div().w(px(200.)).child(Input::new(&group_box).small()))
                .into_any_element(),
            buttons.into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["account-perms"]));
        out.push(
            ui::card(cx, Some(self.tr("ppPerms")), body)
                .text_color(theme.foreground)
                .into_any_element(),
        );
        out
    }
}
