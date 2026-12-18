use super::*;

impl Twc {
    /// A picture of the server taken on purpose, and what is different from it now.
    pub(crate) fn drift_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("driftNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "drift", &self.tr("driftLoad"), json!({}), false))
                .child(self.ask_button(
                    format!("drift-save-{id}"),
                    self.tr("driftSave"),
                    id,
                    "drift-save",
                    "BASELINE",
                    json!({}),
                    self.tr("driftAsk"),
                    "drift",
                    cx,
                ))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["drift", "drift-save"]));
        if let Some(r) = self.m.result(id, "drift").cloned() {
            let saved = r["saved"].as_u64().unwrap_or(0);
            if saved == 0 {
                body.push(ui::muted(cx, self.tr("driftNone")).into_any_element());
            } else {
                let (added, removed) = (list(&r["added"]), list(&r["removed"]));
                body.push(
                    ui::row()
                        .child(ui::chip(
                            if added.is_empty() && removed.is_empty() {
                                cx.theme().success
                            } else {
                                cx.theme().warning
                            },
                            self.trf(
                                "driftSince",
                                &[
                                    ("t", super::stamp(saved)),
                                    ("n", (added.len() + removed.len()).to_string()),
                                ],
                            ),
                        ))
                        .into_any_element(),
                );
                for (line, bad) in added
                    .iter()
                    .map(|l| (l, true))
                    .chain(removed.iter().map(|l| (l, false)))
                {
                    body.push(
                        ui::row()
                            .child(ui::badge(
                                if bad { "serious" } else { "info" },
                                self.tr(if bad { "driftAdded" } else { "driftRemoved" }),
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .child(line.as_str().unwrap_or_default().to_owned()),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        ui::card(cx, Some(self.tr("driftTitle")), body).into_any_element()
    }

    /// The baseline check: what fails is listed, what passes is only counted.
    pub(crate) fn compliance_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut body = vec![
            ui::muted(cx, self.tr("cisNote")).into_any_element(),
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "compliance",
                    &self.tr("cisRun"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["compliance", "cis-fix", "cis-undo"]));
        if let Some(r) = self.m.result(id, "compliance").cloned() {
            let n = |key: &str| r[key].as_u64().unwrap_or(0).to_string();
            body.push(
                ui::row()
                    .child(ui::chip(
                        cx.theme().success,
                        self.trf("cisPassed", &[("n", n("passed"))]),
                    ))
                    .child(ui::chip(
                        cx.theme().danger,
                        self.trf("cisFailed", &[("n", n("failed"))]),
                    ))
                    .child(ui::chip(
                        cx.theme().muted_foreground,
                        self.trf("cisUnknown", &[("n", n("unknown"))]),
                    ))
                    .into_any_element(),
            );
            for c in list(&r["checks"]).iter().filter(|c| c["status"] != "pass") {
                let failed = c["status"] == "fail";
                let detail = format!(
                    "{}: {} · {}: {}",
                    self.tr("cisWant"),
                    s(c, "want"),
                    self.tr("cisFound"),
                    s(c, "found")
                );
                body.push(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            ui::row()
                                .child(ui::badge(
                                    if failed { "serious" } else { "info" },
                                    s(c, "area"),
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().foreground)
                                        .child(s(c, "title")),
                                ),
                        )
                        .child(ui::muted(cx, detail))
                        .children(self.cis_button(id, c, cx))
                        .into_any_element(),
                );
            }
            // What was fixed can be put back.
            for c in list(&r["checks"])
                .iter()
                .filter(|c| c["status"] == "pass" && c["applied"] == true)
            {
                body.push(
                    ui::row()
                        .child(ui::badge("good", self.tr("cisFixed")))
                        .child(div().text_sm().child(s(c, "title")))
                        .children(self.cis_button(id, c, cx))
                        .into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("cisTitle")), body).into_any_element()
    }

    pub(crate) fn apply_fix(
        &mut self,
        ids: Vec<u64>,
        fix: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut blocks = vec![Block::Heading(fix.clone())];
        for id in &ids {
            let user_auth = self
                .m
                .server(*id)
                .map(|s| (s["auth"].clone(), s["user"].clone()));
            let name = self.m.name(*id);
            if let Some((auth, user)) = user_auth {
                if fix == "ssh-password-off" && auth == "password" {
                    blocks.push(Block::Error(format!(
                        "{name}: {}",
                        self.tr("loginPasswordWarn")
                    )));
                }
                if fix == "ssh-root-login-off" && user == "root" {
                    blocks.push(Block::Error(format!(
                        "{name}: {}",
                        self.tr("loginRootWarn")
                    )));
                }
            }
            let preview = self
                .m
                .result(*id, "fixes")
                .map(list)
                .unwrap_or_default()
                .into_iter()
                .find(|f| s(f, "id") == fix)
                .map(|f| s(&f, "preview"));
            if let Some(p) = preview {
                blocks.push(Block::Pre(format!("{name}\n{p}")));
            }
        }
        if fix != "auto-updates-on" {
            blocks.push(Block::Banner(self.tr("autoUndo")));
        }
        let words: &[&str] = if fix == "ssh-password-off" {
            &["APPLY", "KEY LOGIN OK"]
        } else {
            &["APPLY"]
        };
        let targets = ids.clone();
        let done: Done = Box::new(move |twc, typed, window, cx| {
            let then: Cont = {
                let ids = targets.clone();
                Box::new(move |twc, jobs, window, cx| {
                    if !jobs.is_empty() && jobs.iter().all(|j| j["state"] == "done") {
                        let text = twc.tr("fixDone");
                        twc.toast(NotificationType::Success, text, window, cx);
                    }
                    for id in &ids {
                        if twc.m.result(*id, "fixes").is_some() {
                            twc.act(*id, "fixes", json!({}), window, cx);
                        }
                    }
                })
            };
            twc.run(
                "fix-apply",
                &targets,
                json!({"fix": fix}),
                &typed,
                window,
                cx,
                Some(then),
            );
        });
        self.consent(words, blocks, &ids, true, done, window, cx);
    }

    pub(crate) fn security_tab(
        &mut self,
        id: u64,
        _server: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "fixes", &self.tr("load"), json!({}), true)
                .into_any_element(),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &["fixes", "fix-apply", "fix-confirm", "fix-rollback"],
        ));
        out.push(self.drift_card(id, cx));
        out.push(self.compliance_card(id, cx));
        let Some(fixes) = self.m.result(id, "fixes").map(list) else {
            return out;
        };
        let applying = self.m.is_busy(id, "fix-apply");
        // The server's English text is the fallback for a fix this window has no text for.
        let say = |fix: &str, part: &str, fallback: String| {
            let key = format!("fx_{fix}_{part}");
            let text = self.tr(&key);
            if text == key { fallback } else { text }
        };
        let theme = cx.theme().clone();
        let cards: Vec<AnyElement> = fixes
            .iter()
            .map(|x| {
                let met = x["met"] == true;
                let fix_id = s(x, "id");
                let open_key = format!("fix-{id}-{fix_id}");
                let open = self.open.contains(&open_key);
                let title = say(&fix_id, "title", s(x, "title"));
                let applied = s(x, "applied");
                let undo: Option<AnyElement> = (!applied.is_empty()).then(|| {
                    let question = format!("{}: {title}?", self.tr("fixUndo"));
                    self.ask_button(
                        format!("undo-fix-{id}-{fix_id}"),
                        self.tr("fixUndo"),
                        id,
                        "fix-rollback",
                        "ROLLBACK",
                        json!({"id": applied}),
                        question,
                        "fixes",
                        cx,
                    )
                    .into_any_element()
                });
                let header = h_flex()
                    .gap_3()
                    .items_center()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(200.)).child(ui::heading(cx, title)))
                    .child(if undo.is_some() {
                        ui::chip(theme.success, self.tr("fixApplied"))
                    } else if met {
                        ui::chip(theme.success, self.tr("fixReady"))
                    } else if tw_client::i18n::already_done(&s(x, "reason")) {
                        ui::chip(theme.success, self.tr("fixAlready"))
                    } else {
                        ui::chip(theme.warning, self.tr("fixBlocked"))
                    })
                    .child(match undo {
                        Some(undo) => undo,
                        None => {
                            let fix_id = fix_id.clone();
                            ui::button(SharedString::from(format!("apply-fix-{id}-{fix_id}")))
                                .outline()
                                .small()
                                .label(self.tr("apply"))
                                .disabled(!met || applying)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_fix(vec![id], fix_id.clone(), window, cx)
                                }))
                                .into_any_element()
                        }
                    });
                let mut body = vec![header.into_any_element()];
                if !met && !tw_client::i18n::already_done(&s(x, "reason")) {
                    body.push(
                        ui::callout(
                            cx,
                            theme.warning,
                            tw_client::i18n::reason_text(self.lang(), &s(x, "reason")),
                        )
                        .into_any_element(),
                    );
                }
                if !open {
                    // Closed: one line of what it does; everything else behind the button.
                    body.push(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(say(&fix_id, "effect", s(x, "effect")))
                            .into_any_element(),
                    );
                }
                body.push(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .when(!open, |d| d.hidden())
                        .child(
                            div()
                                .w(px(80.))
                                .flex_none()
                                .text_xs()
                                .text_color(theme.success)
                                .child(self.tr("effectLabel")),
                        )
                        .child(div().flex_1().min_w_0().text_sm().child(say(
                            &fix_id,
                            "effect",
                            s(x, "effect"),
                        )))
                        .into_any_element(),
                );
                body.push(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .when(!open, |d| d.hidden())
                        .child(
                            div()
                                .w(px(80.))
                                .flex_none()
                                .text_xs()
                                .text_color(theme.warning)
                                .child(self.tr("riskLabel")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(say(&fix_id, "risk", s(x, "risk"))),
                        )
                        .into_any_element(),
                );
                body.push(
                    ui::button(SharedString::from(format!("fix-preview-{id}-{fix_id}")))
                        .ghost()
                        .label(if open {
                            self.tr("collapse")
                        } else {
                            self.tr("whatChanges")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open.remove(&open_key) {
                                this.open.insert(open_key.clone());
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                if open {
                    body.push(ui::pre(cx, s(x, "preview")).into_any_element());
                }
                ui::card(cx, None, body).into_any_element()
            })
            .collect();
        out.push(v_flex().w_full().gap_3().children(cards).into_any_element());
        out
    }

    pub(crate) fn access_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            self.action_button(cx, id, "access", &self.tr("load"), json!({}), true)
                .into_any_element(),
            self.tunnels_card(id, window, cx),
            self.vpn_card(id, window, cx),
        ];
        out.extend(self.status_for(
            cx,
            id,
            &["access", "firewall", "account-remove", "account-key-remove"],
        ));
        let Some(a) = self.m.result(id, "access").cloned() else {
            out.extend(self.people_cards(id, window, cx));
            return out;
        };
        let theme = cx.theme().clone();
        // Accounts and their keys: one block for each person.
        let mut rows: Vec<AnyElement> = Vec::new();
        for u in list(&a["users"]) {
            let keys = list(&u["keys"]);
            let name = s(&u, "name");
            let removable = u["uid"].as_u64().unwrap_or(0) >= 1000;
            let mut head = ui::row()
                .gap_2()
                .child(ui::icon("user", 15., theme.muted_foreground))
                .child(
                    div()
                        .min_w(px(90.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(name.clone()),
                )
                .when(u["sudo"] == true, |r| {
                    r.child(ui::chip(theme.warning, self.tr("accSudo")))
                })
                .child(if u["password"] == true {
                    ui::chip(theme.warning, self.tr("accPass"))
                } else {
                    ui::chip(theme.success, self.tr("accNoPass"))
                })
                .child(ui::chip(
                    theme.primary,
                    self.trf("accKeys", &[("n", keys.len().to_string())]),
                ))
                .child(ui::muted(cx, s(&u, "shell")))
                .child(div().flex_1());
            if removable {
                for (home, label, ask, key) in [
                    (false, "accDelete", "accAskDelete", "del"),
                    (true, "accDeleteHome", "accAskDeleteHome", "delh"),
                ] {
                    head = head.child(self.ask_danger(
                        format!("acc-{key}-{id}-{name}"),
                        self.tr(label),
                        id,
                        "account-remove",
                        "REMOVE",
                        json!({"name": name, "home": home}),
                        self.trf(ask, &[("name", name.clone())]),
                        "access",
                        cx,
                    ));
                }
            }
            let mut col = v_flex()
                .w_full()
                .gap_2()
                .p_3()
                .rounded_lg()
                .bg(theme.background.opacity(0.4))
                .child(head);
            for (at, k) in keys.iter().enumerate() {
                let fingerprint = s(k, "fingerprint");
                let line = ui::row()
                    .w_full()
                    .gap_2()
                    .flex_nowrap()
                    .child(ui::icon("circle-check", 13., theme.muted_foreground))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} {} {}{}",
                                s(k, "kind"),
                                fingerprint,
                                s(k, "comment"),
                                if k["restricted"] == true {
                                    format!("  ({})", self.tr("accRestricted"))
                                } else {
                                    String::new()
                                }
                            )),
                    )
                    .child(self.ask_danger(
                        format!("acc-key-del-{id}-{name}-{at}"),
                        self.tr("accKeyDelete"),
                        id,
                        "account-key-remove",
                        "REMOVE",
                        json!({"name": name, "fingerprint": fingerprint}),
                        self.trf(
                            "accAskKeyDelete",
                            &[("name", name.clone()), ("key", fingerprint.clone())],
                        ),
                        "access",
                        cx,
                    ));
                col = col.child(line);
            }
            rows.push(col.into_any_element());
        }
        out.push(ui::card(cx, Some(self.tr("accUsers")), rows).into_any_element());
        // SSH settings with their meaning, the risky values marked.
        let ssh: Vec<(String, String)> = list(&a["ssh"])
            .iter()
            .filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned())))
            .collect();
        if !ssh.is_empty() {
            let mut body = self.ssh_rows(&ssh, cx);
            for (k, v) in &ssh {
                if k == "permitrootlogin" && v == "yes" {
                    body.push(
                        ui::callout(cx, theme.danger, self.tr("accSshWarnRoot")).into_any_element(),
                    );
                }
                if k == "passwordauthentication" && v == "yes" {
                    body.push(
                        ui::callout(cx, theme.warning, self.tr("accSshWarnPass"))
                            .into_any_element(),
                    );
                }
            }
            out.push(ui::card(cx, Some(self.tr("accSsh")), body).into_any_element());
        }
        // Failures and fail2ban.
        let failed = a["failed_total"].as_u64().unwrap_or(0);
        let mut body = vec![if failed == 0 {
            ui::callout(cx, theme.success, self.tr("accNoFailed")).into_any_element()
        } else {
            ui::callout(
                cx,
                theme.warning,
                self.trf("accFailed", &[("n", failed.to_string())]),
            )
            .into_any_element()
        }];
        let top = list(&a["failed_top"]);
        if !top.is_empty() {
            body.push(
                ui::row()
                    .child(ui::muted(cx, self.tr("accTop")))
                    .children(top.iter().map(|p| {
                        ui::chip(
                            theme.warning,
                            format!("{} · {}", p[0].as_str().unwrap_or_default(), p[1]),
                        )
                    }))
                    .into_any_element(),
            );
        }
        body.push(match a["fail2ban"].as_str() {
            Some(text) => {
                ui::muted(cx, format!("{}: {text}", self.tr("accF2b"))).into_any_element()
            }
            None => ui::muted(cx, self.tr("accNoF2b")).into_any_element(),
        });
        out.push(ui::card(cx, Some(self.tr("accLoginsTitle")), body).into_any_element());
        out.push(self.f2b_card(id, cx));
        let logins = strings(&a["logins"]);
        if !logins.is_empty() {
            out.push(
                ui::card(
                    cx,
                    Some(self.tr("accLogins")),
                    vec![ui::pre(cx, logins.join("\n")).into_any_element()],
                )
                .into_any_element(),
            );
        }
        out.push(self.firewall_card(id, &a["firewall"], window, cx));
        out.extend(self.people_cards(id, window, cx));
        out
    }

    /// One line for each SSH setting: what it is in words, its value, and whether that is safe.
    fn ssh_rows(&self, ssh: &[(String, String)], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        ssh.iter()
            .map(|(key, value)| {
                // (name, tone) where the tone is good, warn, bad or plain.
                let (name, tone): (&str, &str) = match (key.as_str(), value.as_str()) {
                    ("port", v) => ("sshPort", if v == "22" { "plain" } else { "good" }),
                    ("permitrootlogin", "no") => ("sshRoot", "good"),
                    ("permitrootlogin", "yes") => ("sshRoot", "bad"),
                    ("permitrootlogin", _) => ("sshRoot", "warn"),
                    ("passwordauthentication", "no") => ("sshPass", "good"),
                    ("passwordauthentication", _) => ("sshPass", "warn"),
                    ("pubkeyauthentication", "yes") => ("sshKey", "good"),
                    ("pubkeyauthentication", _) => ("sshKey", "warn"),
                    ("permitemptypasswords", "no") => ("sshEmpty", "good"),
                    ("permitemptypasswords", _) => ("sshEmpty", "bad"),
                    ("maxauthtries", v) => (
                        "sshTries",
                        if v.parse::<u32>().is_ok_and(|n| n <= 4) {
                            "good"
                        } else {
                            "plain"
                        },
                    ),
                    ("x11forwarding", "no") => ("sshX11", "good"),
                    ("x11forwarding", _) => ("sshX11", "plain"),
                    _ => ("", "plain"),
                };
                let label = if name.is_empty() {
                    key.clone()
                } else {
                    self.tr(name)
                };
                let shown = match value.as_str() {
                    "yes" => self.tr("yes"),
                    "no" => self.tr("no"),
                    "prohibit-password" | "without-password" => self.tr("sshKeyOnly"),
                    other => other.to_owned(),
                };
                let color = match tone {
                    "good" => theme.success,
                    "warn" => theme.warning,
                    "bad" => theme.danger,
                    _ => theme.muted_foreground,
                };
                let hint = if name.is_empty() {
                    String::new()
                } else {
                    self.tr(&format!("{name}Hint"))
                };
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .py_1()
                    .child(
                        div()
                            .w(px(190.))
                            .flex_none()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(label),
                    )
                    .child(div().w(px(110.)).flex_none().child(ui::chip(color, shown)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hint),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// fail2ban: switch it on, see who is banned, let one address out.
    fn f2b_card(&mut self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut body = vec![
            ui::muted(cx, self.tr("f2bNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "f2b", &self.tr("f2bLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["f2b", "f2b-on", "f2b-off", "f2b-unban"]));
        if let Some(st) = self.m.result(id, "f2b").cloned() {
            let (installed, running, ours) = (
                st["installed"] == true,
                st["running"] == true,
                st["ours"] == true,
            );
            body.push(
                ui::row()
                    .child(ui::chip(
                        if running {
                            theme.success
                        } else {
                            theme.warning
                        },
                        self.tr(if running {
                            "f2bRunning"
                        } else if installed {
                            "f2bStopped"
                        } else {
                            "f2bMissing"
                        }),
                    ))
                    .child(ui::muted(
                        cx,
                        self.trf(
                            "f2bStats",
                            &[
                                ("banned", st["total_banned"].to_string()),
                                ("failed", st["total_failed"].to_string()),
                            ],
                        ),
                    ))
                    .into_any_element(),
            );
            let mut buttons = ui::row().gap_2();
            if !(running && ours) {
                buttons = buttons.child(self.ask_button(
                    format!("f2b-on-{id}"),
                    self.tr("f2bOn"),
                    id,
                    "f2b-on",
                    "GUARD",
                    json!({}),
                    self.tr("f2bAskOn"),
                    "f2b",
                    cx,
                ));
            }
            if ours {
                buttons = buttons.child(self.ask_danger(
                    format!("f2b-off-{id}"),
                    self.tr("f2bOff"),
                    id,
                    "f2b-off",
                    "GUARD",
                    json!({}),
                    self.tr("f2bAskOff"),
                    "f2b",
                    cx,
                ));
            }
            body.push(buttons.into_any_element());
            for address in strings(&st["banned"]) {
                body.push(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(ui::icon("circle-x", 14., theme.danger))
                        .child(div().flex_1().text_sm().child(address.clone()))
                        .child(self.ask_button(
                            format!("f2b-unban-{id}-{address}"),
                            self.tr("f2bUnban"),
                            id,
                            "f2b-unban",
                            "GUARD",
                            json!({"address": address}),
                            self.trf("f2bAskUnban", &[("address", address.clone())]),
                            "f2b",
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }
        ui::card(cx, Some(self.tr("f2bTitle")), body).into_any_element()
    }

    pub(crate) fn firewall_card(
        &mut self,
        id: u64,
        fw: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let tool = s(fw, "tool");
        let active = fw["active"] == true;
        let (port, proto) = match self.access_form.get(&id) {
            Some((i, p)) => (i.clone(), *p),
            None => {
                let hint = self.tr("fwPort");
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
                self.access_form.insert(id, (input.clone(), "tcp"));
                (input, "tcp")
            }
        };
        let mut body = vec![
            ui::row()
                .child(ui::chip(
                    if active { theme.success } else { theme.warning },
                    format!(
                        "{tool} · {}",
                        self.tr(if tool == "none" {
                            "fwNone"
                        } else if active {
                            "fwOn"
                        } else {
                            "fwOff"
                        })
                    ),
                ))
                .into_any_element(),
        ];
        for r in list(&fw["rules"]) {
            let text = s(&r, "text");
            // Only a rule written as `port/protocol ALLOW IN` can be taken away from here.
            let spec = text
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned();
            let simple = spec
                .split_once('/')
                .is_some_and(|(p, pr)| p.parse::<u16>().is_ok() && ["tcp", "udp"].contains(&pr))
                && text.contains("ALLOW IN");
            let n = s(&r, "number");
            let remove = simple.then(|| {
                let (p, pr) = spec
                    .split_once('/')
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    .unwrap_or_default();
                ui::button(SharedString::from(format!("fw-del-{id}-{n}")))
                    .ghost()
                    .danger()
                    .label(self.tr("fwRuleDel"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let number: u64 = p.parse().unwrap_or(0);
                        this.firewall_change(id, "delete", number, &pr, window, cx)
                    }))
            });
            body.push(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(text),
                    )
                    .children(remove)
                    .into_any_element(),
            );
        }
        if tool == "ufw" && active {
            let go = |action: &'static str, label: &str, danger: bool, cx: &mut Context<Self>| {
                let port = port.clone();
                let b = ui::button(SharedString::from(format!("fw-{action}-{id}")))
                    .small()
                    .label(label.to_owned());
                let b = if danger { b.danger() } else { b.outline() };
                b.on_click(cx.listener(move |this, _, window, cx| {
                    let number: u64 = port.read(cx).value().trim().parse().unwrap_or(0);
                    let proto = this.access_form.get(&id).map_or("tcp", |f| f.1);
                    this.firewall_change(id, action, number, proto, window, cx)
                }))
            };
            body.push(
                ui::row()
                    .items_center()
                    .child(div().w(px(110.)).child(Input::new(&port).small()))
                    .children(["tcp", "udp"].map(|p| {
                        ui::button(SharedString::from(format!("fw-proto-{id}-{p}")))
                            .label(p)
                            .when(proto == p, |b| b.outline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = this.access_form.get_mut(&id) {
                                    f.1 = p;
                                }
                                cx.notify();
                            }))
                    }))
                    .child(go("allow", &self.tr("fwAllow"), false, cx))
                    .child(go("deny", &self.tr("fwDeny"), true, cx))
                    .child(go("delete", &self.tr("fwRemove"), true, cx))
                    .into_any_element(),
            );
            body.push(ui::muted(cx, self.tr("fwNote")).into_any_element());
        } else {
            body.push(ui::muted(cx, self.tr("fwNoUfw")).into_any_element());
        }
        ui::card(cx, Some(self.tr("fwTitle")), body).into_any_element()
    }

    pub(crate) fn firewall_change(
        &mut self,
        id: u64,
        action: &'static str,
        port: u64,
        proto: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = format!("{action} {port}/{proto}");
        let summary = self.trf("fwConfirm", &[("what", what)]);
        self.confirmed(
            id,
            "firewall",
            "FIREWALL",
            json!({"action": action, "port": port, "proto": proto}),
            summary,
            "access",
            window,
            cx,
        );
    }

    pub(crate) fn cis_button(
        &self,
        id: u64,
        check: &Value,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fix = check["fix"].as_str()?.to_owned();
        let (action, word, label) = if check["applied"] == true {
            ("cis-undo", "UNDO", self.tr("cisUndoBtn"))
        } else {
            ("cis-fix", "FIX", self.tr("cisFixBtn"))
        };
        let question = format!("{label}: {}", s(check, "title"));
        let button = self.ask_button(
            format!("cis-{id}-{fix}"),
            label,
            id,
            action,
            word,
            json!({"fix": fix}),
            question,
            "compliance",
            cx,
        );
        // In a row, so that the button keeps its own width instead of filling the card.
        Some(ui::row().child(button).into_any_element())
    }

    /// Shown after a refresh that could not check a repository because of its key.
    pub(crate) fn repo_keys_card(&mut self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = self
            .m
            .result(id, "refresh")
            .and_then(|r| r["text"].as_str())
            .and_then(|t| {
                t.lines()
                    .rev()
                    .find(|l| l.starts_with("Updated, except for"))
            })
            .filter(|l| l.contains("signing key"))?
            .to_owned();
        let mut body = vec![
            ui::banner(cx, self.tr("repoKeysNote"), false).into_any_element(),
            ui::muted(cx, note).into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["repo-keys"]));
        let button = self.ask_button(
            format!("repo-keys-{id}"),
            self.tr("repoKeysBtn"),
            id,
            "repo-keys",
            "KEY",
            json!({}),
            self.tr("repoKeysAsk"),
            "refresh",
            cx,
        );
        body.push(ui::row().child(button).into_any_element());
        Some(ui::card(cx, None, body).into_any_element())
    }
}
