use super::*;

impl Twc {
    /// Preview on every server, show what each would get, ask for the word, install.
    pub(crate) fn install_programs(
        &mut self,
        ids: Vec<u64>,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() || names.is_empty() {
            return;
        }
        let text = self.tr("preparing");
        self.toast(NotificationType::Info, text, window, cx);
        let then: Cont = {
            let names = names.clone();
            Box::new(move |twc, jobs, window, cx| {
                let ready: Vec<(u64, Value)> = jobs
                    .iter()
                    .filter(|j| j["state"] == "done")
                    .filter_map(|j| Some((j["server"].as_u64()?, j["result"].clone())))
                    .collect();
                let work: Vec<(u64, Value)> = ready
                    .iter()
                    .filter(|r| !list(&r.1["plan"]).is_empty())
                    .cloned()
                    .collect();
                if work.is_empty() {
                    if !ready.is_empty() {
                        let text = twc.tr("nothingToInstall");
                        twc.toast(NotificationType::Info, text, window, cx);
                    }
                    return;
                }
                let mut blocks = Vec::new();
                for (server, r) in &ready {
                    let plan = list(&r["plan"]);
                    let wanted = strings(&r["names"]);
                    let mut heading = twc.m.name(*server);
                    if !plan.is_empty() {
                        heading = format!(
                            "{heading} — {}",
                            twc.trf("toInstall", &[("n", plan.len().to_string())])
                        );
                    }
                    blocks.push(Block::Heading(heading));
                    if !plan.is_empty() {
                        let lines: Vec<String> = plan
                            .iter()
                            .map(|x| {
                                let tail = if !s(x, "old").is_empty() {
                                    format!("{} → {}", s(x, "old"), s(x, "new"))
                                } else if wanted.contains(&s(x, "name")) {
                                    s(x, "new")
                                } else {
                                    format!("{} ({})", s(x, "new"), twc.tr("newDep"))
                                };
                                format!("{}  {tail}", s(x, "name"))
                            })
                            .collect();
                        blocks.push(Block::Pre(lines.join("\n")));
                    }
                    for v in list(&r["repositories"]) {
                        blocks.push(Block::Banner(format!(
                            "{} {}",
                            twc.trf("connectsRepo", &[("name", s(&v, "name"))]),
                            s(&v, "url")
                        )));
                    }
                    for name in strings(&r["snaps"]) {
                        blocks.push(Block::Banner(twc.trf("snapNote", &[("name", name)])));
                    }
                    let installed = strings(&r["installed"]);
                    if !installed.is_empty() {
                        blocks.push(Block::Muted(
                            twc.trf("alreadyThere", &[("list", installed.join(", "))]),
                        ));
                    }
                    let unavailable = strings(&r["unavailable"]);
                    if !unavailable.is_empty() {
                        blocks.push(Block::Muted(
                            twc.trf("notOffered", &[("list", unavailable.join(", "))]),
                        ));
                    }
                }
                blocks.push(Block::Muted(twc.tr("programsNote")));
                let server_ids: Vec<u64> = work.iter().map(|w| w.0).collect();
                let done: Done = {
                    let names = names.clone();
                    Box::new(move |twc, words, window, cx| {
                        twc.bulk = Some(("install".into(), work.iter().map(|w| w.0).collect()));
                        let mut started = Vec::new();
                        for (server, r) in &work {
                            let pins: Vec<Value> = list(&r["repositories"])
                                .iter()
                                .map(|v| v["pin"].clone())
                                .collect();
                            let params = json!({"names": r["names"], "plan": r["plan"], "repositories": pins});
                            if let Ok(j) = twc.m.start("install", &[*server], params, &words) {
                                started.extend(j);
                            }
                        }
                        let (work, names) = (work.clone(), names.clone());
                        twc.batches_push(
                            started,
                            Box::new(move |twc, done, window, cx| {
                                let stale: Vec<u64> = done
                                    .iter()
                                    .filter(|j| j["kind"] == "stale-plan")
                                    .filter_map(|j| j["server"].as_u64())
                                    .collect();
                                for (server, r) in &work {
                                    if done
                                        .iter()
                                        .any(|j| j["server"] == *server && j["state"] == "done")
                                    {
                                        for n in strings(&r["names"]) {
                                            twc.m.form(*server).programs.remove(&n);
                                            twc.bulk_programs.remove(&n);
                                        }
                                    }
                                    twc.act(*server, "programs", json!({}), window, cx);
                                    twc.act(*server, "overview", json!({}), window, cx);
                                }
                                if !stale.is_empty() {
                                    let text = twc.tr("planChanged");
                                    twc.toast(NotificationType::Warning, text, window, cx);
                                    twc.install_programs(stale, names, window, cx);
                                }
                            }),
                        );
                        let _ = window;
                        cx.notify();
                    })
                };
                twc.consent(&["INSTALL"], blocks, &server_ids, false, done, window, cx);
            })
        };
        let mut started = Vec::new();
        for id in &ids {
            match self
                .m
                .start("preview-programs", &[*id], json!({"names": names}), &[])
            {
                Ok(j) => started.extend(j),
                Err(e) => {
                    let text = error_text(self.lang(), &e);
                    self.error(text, window, cx);
                }
            }
        }
        self.batches_push(started, then);
    }

    /// Uninstalling: first work out what would go with the program, show it, and only after
    /// the typed word remove it. The catalogue is read again afterwards.
    pub(crate) fn remove_programs(
        &mut self,
        id: u64,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.tr("preparingRemove");
        self.toast(NotificationType::Info, text, window, cx);
        let then: Cont = Box::new(move |twc, jobs, window, cx| {
            let Some(r) = jobs
                .iter()
                .find(|j| j["state"] == "done")
                .map(|j| j["result"].clone())
            else {
                return;
            };
            let plan = list(&r["plan"]);
            if plan.is_empty() {
                let text = twc.tr("nothingToRemove");
                twc.toast(NotificationType::Info, text, window, cx);
                return;
            }
            let lines: Vec<String> = plan
                .iter()
                .map(|x| format!("{}  {}", s(x, "name"), s(x, "old")))
                .collect();
            let blocks = vec![
                Block::Heading(format!(
                    "{} — {}",
                    twc.m.name(id),
                    twc.trf("willRemove", &[("n", plan.len().to_string())])
                )),
                Block::Pre(lines.join("\n")),
                Block::Banner(twc.tr("removeNote")),
            ];
            let done: Done = Box::new(move |twc, words, window, cx| {
                let params = json!({"names": r["names"], "plan": r["plan"]});
                let after: Cont = Box::new(move |twc, _, window, cx| {
                    twc.act(id, "programs", json!({}), window, cx);
                    twc.act(id, "overview", json!({}), window, cx);
                });
                twc.run("remove", &[id], params, &words, window, cx, Some(after));
            });
            twc.consent(&["REMOVE"], blocks, &[id], true, done, window, cx);
        });
        self.run(
            "preview-remove",
            &[id],
            json!({"names": names}),
            &[],
            window,
            cx,
            Some(then),
        );
    }

    /// The catalogue with tick boxes, grouped as `ht` sends it.
    pub(crate) fn catalogue_list(
        &self,
        cx: &mut Context<Self>,
        prefix: &str,
        entries: &[Value],
        chosen: &BTreeSet<String>,
        bulk: bool,
        id: u64,
    ) -> Vec<AnyElement> {
        let mut categories: Vec<String> = Vec::new();
        for e in entries {
            let c = s(e, "category");
            if !categories.contains(&c) {
                categories.push(c);
            }
        }
        categories
            .into_iter()
            .enumerate()
            .map(|(index, category)| {
                let inside: Vec<&Value> = entries
                    .iter()
                    .filter(|e| s(e, "category") == category)
                    .collect();
                let missing: Vec<String> = inside
                    .iter()
                    .filter(|e| e["installed"] != true)
                    .map(|e| s(e, "name"))
                    .collect();
                let title = {
                    let key = format!("c_{category}");
                    let text = self.tr(&key);
                    if text == key { category.clone() } else { text }
                };
                let none_missing = missing.is_empty();
                let tick = ui::button(SharedString::from(format!("{prefix}tickcat-{category}")))
                    .label(self.tr("tickCategory"))
                    .disabled(none_missing)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let set = if bulk {
                            &mut this.bulk_programs
                        } else {
                            &mut this.m.form(id).programs
                        };
                        set.extend(missing.iter().cloned());
                        cx.notify();
                    }));
                let rows: Vec<AnyElement> = inside
                    .iter()
                    .map(|e| {
                        let name = s(e, "name");
                        let installed = e["installed"] == true;
                        let n = name.clone();
                        let lead: AnyElement = if installed {
                            div()
                                .w(px(20.))
                                .text_color(cx.theme().success)
                                .child("✓")
                                .into_any_element()
                        } else {
                            self.checkbox(
                                format!("{prefix}{name}"),
                                chosen.contains(&name),
                                cx,
                                move |this, on| {
                                    let set = if bulk {
                                        &mut this.bulk_programs
                                    } else {
                                        &mut this.m.form(id).programs
                                    };
                                    if on {
                                        set.insert(n.clone());
                                    } else {
                                        set.remove(&n);
                                    }
                                },
                            )
                            .into_any_element()
                        };
                        let how = e["method"]["kind"].as_str().unwrap_or("none");
                        let managed =
                            e["managed"] != false || matches!(how, "apt" | "snap" | "files");
                        let how_text = match how {
                            "apt" => format!("apt: {}", s(&e["method"], "what")),
                            "snap" => format!("snap: {}", s(&e["method"], "what")),
                            "files" => format!(
                                "{}: {}",
                                self.tr("byHand"),
                                list(&e["method"]["what"])
                                    .first()
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                            ),
                            "other" => s(&e["method"], "what"),
                            _ => self.tr("otherWay"),
                        };
                        let remove = (installed && managed && !bulk).then(|| {
                            let n = name.clone();
                            ui::button(SharedString::from(format!("rm-{prefix}{name}")))
                                .ghost()
                                .danger()
                                .label(self.tr("uninstall"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_programs(id, vec![n.clone()], window, cx)
                                }))
                        });
                        // One program at once: the same list as the bar below, with one name.
                        let install_one = (!installed && !bulk).then(|| {
                            let n = name.clone();
                            ui::button(SharedString::from(format!("in-{prefix}{name}")))
                                .primary()
                                .label(self.tr("install"))
                                .disabled(
                                    self.m.is_busy(id, "install")
                                        || self.m.is_busy(id, "preview-programs"),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.install_programs(vec![id], vec![n.clone()], window, cx)
                                }))
                        });
                        h_flex()
                            .gap_3()
                            .py_1()
                            .items_center()
                            .child(lead)
                            .child(
                                div()
                                    .w(px(140.))
                                    .flex_none()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(s(e, "about")),
                            )
                            .when(!s(e, "note").is_empty(), |d| {
                                d.child(ui::badge("", s(e, "note")))
                            })
                            .when(!s(e, "source").is_empty() && !installed, |d| {
                                d.child(ui::badge(
                                    "warn",
                                    self.trf("fromMaker", &[("name", s(e, "source"))]),
                                ))
                            })
                            .when(installed && e["managed"] == false, |d| {
                                d.child(ui::badge("", how_text.clone()))
                            })
                            .children(install_one)
                            .children(remove)
                            .into_any_element()
                    })
                    .collect();
                // The first group is open, the others closed; a click turns it round.
                let fold_key = format!("cat-{prefix}{id}-{category}");
                let unfolded = self.open.contains(&fold_key) != (index == 0);
                let have = inside.iter().filter(|e| e["installed"] == true).count();
                let head = ui::row()
                    .child(
                        ui::button(SharedString::from(format!("{prefix}fold-{category}")))
                            .ghost()
                            .small()
                            .label(format!(
                                "{} {title}  ·  {have}/{}",
                                if unfolded { "▾" } else { "▸" },
                                inside.len()
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.open.remove(&fold_key) {
                                    this.open.insert(fold_key.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .when(unfolded, |r| r.child(tick));
                let mut body = vec![head.into_any_element()];
                if unfolded {
                    body.push(v_flex().children(rows).into_any_element());
                }
                ui::card(cx, None, body).into_any_element()
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn catalogue_bar(
        &self,
        cx: &mut Context<Self>,
        entries: &[Value],
        chosen: &BTreeSet<String>,
        busy: bool,
        ids: Vec<u64>,
        bulk: bool,
        id: u64,
    ) -> AnyElement {
        // Ticks for programs that are installed by now do not count.
        let names: Vec<String> = entries
            .iter()
            .filter(|e| e["installed"] != true && chosen.contains(&s(e, "name")))
            .map(|e| s(e, "name"))
            .collect();
        let installed = entries.iter().filter(|e| e["installed"] == true).count();
        let count = names.len();
        ui::card(
            cx,
            None,
            vec![
                ui::row()
                    .child(ui::text(
                        cx,
                        self.trf(
                            "installedOf",
                            &[
                                ("n", installed.to_string()),
                                ("m", entries.len().to_string()),
                            ],
                        ),
                    ))
                    .child(ui::badge(
                        if count > 0 { "good" } else { "" },
                        self.trf("ticked", &[("n", count.to_string())]),
                    ))
                    .child(div().flex_1())
                    .child(
                        ui::button(SharedString::from(format!("clear-programs-{bulk}-{id}")))
                            .label(self.tr("clear"))
                            .disabled(chosen.is_empty())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if bulk {
                                    this.bulk_programs.clear();
                                } else {
                                    this.m.form(id).programs.clear();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::button(SharedString::from(format!("install-programs-{bulk}-{id}")))
                            .primary()
                            .label(format!("{} ({count})", self.tr("install")))
                            .disabled(names.is_empty() || busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.install_programs(ids.clone(), names.clone(), window, cx)
                            })),
                    )
                    .into_any_element(),
            ],
        )
        .into_any_element()
    }

    pub(crate) fn programs_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let refresh_busy = self.m.is_busy(id, "refresh");
        let controls = ui::row()
            .child(self.action_button(
                cx,
                id,
                "programs",
                &self.tr("loadCatalogue"),
                json!({}),
                true,
            ))
            .child(
                ui::button(SharedString::from(format!("refresh-programs-{id}")))
                    .label(self.tr("refreshIndexes"))
                    .loading(refresh_busy)
                    .disabled(refresh_busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let then: Cont = Box::new(move |twc, _, window, cx| {
                            twc.act(id, "programs", json!({}), window, cx)
                        });
                        this.run_refresh(id, then, window, cx);
                    })),
            );
        let mut out = vec![controls.into_any_element()];
        out.extend(self.status_for(
            cx,
            id,
            &[
                "programs",
                "refresh",
                "preview-programs",
                "install",
                "preview-remove",
                "remove",
            ],
        ));
        out.extend(self.repo_keys_card(id, cx));
        if let Some(done) = self.m.result(id, "install").cloned() {
            out.push(self.result_card(
                cx,
                &format!("install-{id}"),
                self.tr("installDone"),
                &s(&done, "text"),
                Some(self.tr("restartHint")),
            ));
        }
        if let Some(done) = self.m.result(id, "remove").cloned() {
            out.push(self.result_card(
                cx,
                &format!("remove-{id}"),
                self.tr("removeDone"),
                &s(&done, "text"),
                None,
            ));
        }
        let Some(entries) = self.m.result(id, "programs").map(list) else {
            return out;
        };
        let chosen = self.m.form(id).programs.clone();
        let busy = self.m.is_busy(id, "install") || self.m.is_busy(id, "preview-programs");
        out.push(self.catalogue_bar(cx, &entries, &chosen, busy, vec![id], false, id));
        out.push(ui::muted(cx, self.tr("programsNote")).into_any_element());
        out.extend(self.catalogue_list(cx, "prog-", &entries, &chosen, false, id));
        out
    }

    /// One catalogue for several servers: what each offers and has.
    pub(crate) fn bulk_catalogue(
        &mut self,
        cx: &mut Context<Self>,
        ids: &[u64],
    ) -> Vec<AnyElement> {
        let loaded: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| self.m.result(*id, "programs").is_some())
            .collect();
        if loaded.is_empty() {
            return Vec::new();
        }
        let mut order: Vec<String> = Vec::new();
        let mut merged: Vec<(Value, usize, usize)> = Vec::new();
        for id in &loaded {
            for e in self.m.result(*id, "programs").map(list).unwrap_or_default() {
                let c = s(&e, "category");
                if !order.contains(&c) {
                    order.push(c);
                }
                match merged.iter_mut().find(|m| m.0["name"] == e["name"]) {
                    Some(m) => {
                        m.2 += 1;
                        m.1 += usize::from(e["installed"] == true);
                    }
                    None => merged.push((e.clone(), usize::from(e["installed"] == true), 1)),
                }
            }
        }
        merged.sort_by_key(|m| order.iter().position(|c| *c == s(&m.0, "category")));
        let entries: Vec<Value> = merged
            .into_iter()
            .map(|(mut e, have, offered)| {
                let mut notes = Vec::new();
                if have > 0 && have < offered {
                    notes.push(self.trf(
                        "haveOn",
                        &[("n", have.to_string()), ("m", offered.to_string())],
                    ));
                }
                if offered < loaded.len() {
                    notes.push(self.trf(
                        "offeredOn",
                        &[("n", offered.to_string()), ("m", loaded.len().to_string())],
                    ));
                }
                e["installed"] = json!(have == offered);
                e["note"] = json!(notes.join(", "));
                e
            })
            .collect();
        let busy = loaded
            .iter()
            .any(|id| self.m.is_busy(*id, "install") || self.m.is_busy(*id, "preview-programs"));
        let chosen = self.bulk_programs.clone();
        let mut out =
            vec![self.catalogue_bar(cx, &entries, &chosen, busy, loaded.clone(), true, 0)];
        out.push(ui::muted(cx, self.tr("programsNote")).into_any_element());
        out.extend(self.catalogue_list(cx, "bulk-prog-", &entries, &chosen, true, 0));
        out
    }
}
