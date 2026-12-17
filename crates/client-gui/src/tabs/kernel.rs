use super::*;

/// The templates a kernel can be built from, in the order they are offered.
const TEMPLATES: [&str; 5] = ["low-latency", "web", "database", "files", "blockchain"];

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Done,
    Now,
    Later,
}

impl Twc {
    /// One step of the way: a number, what it is, where it stands, and what to press.
    fn kernel_step(
        &self,
        cx: &mut Context<Self>,
        n: usize,
        title: String,
        step: Step,
        mut body: Vec<AnyElement>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (color, mark) = match step {
            Step::Done => (theme.success, self.tr("krDone")),
            Step::Now => (theme.primary, self.tr("krNow")),
            Step::Later => (theme.muted_foreground, self.tr("krLater")),
        };
        body.insert(
            0,
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .size(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(color)
                        .text_sm()
                        .font_semibold()
                        .text_color(color)
                        .child(if step == Step::Done {
                            "✓".to_owned()
                        } else {
                            n.to_string()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_base()
                        .font_semibold()
                        .text_color(if step == Step::Later {
                            theme.muted_foreground
                        } else {
                            theme.foreground
                        })
                        .child(title),
                )
                .child(ui::chip(color, mark))
                .into_any_element(),
        );
        ui::card(cx, None, body).into_any_element()
    }

    pub(crate) fn kernel_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        if !self.kernel_forms.contains_key(&id) {
            let version = cx.new(|cx| InputState::new(window, cx).placeholder("6.12.3"));
            let hint = self.tr("krNameHint");
            let name = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            self.kernel_forms.insert(id, (version, name));
        }
        let (version_input, name_input) = self.kernel_forms[&id].clone();
        let profile = self
            .kernel_profile
            .get(&id)
            .copied()
            .unwrap_or("low-latency");

        let mut out = vec![ui::callout(cx, theme.primary, self.tr("krWhy")).into_any_element()];
        out.push(
            ui::row()
                .child(self.action_button(
                    cx,
                    id,
                    "kernel-state",
                    &self.tr("krRefresh"),
                    json!({}),
                    false,
                ))
                .into_any_element(),
        );
        out.extend(self.status_for(
            cx,
            id,
            &[
                "kernel-state",
                "kernel-build",
                "kernel-build-stop",
                "kernel-baseline",
                "kernel-install",
                "kernel-trial",
                "kernel-measure",
                "kernel-decide",
                "kernel-revert",
                "kernel-remove",
                "reboot",
            ],
        ));
        let Some(state) = self.m.result(id, "kernel-state").cloned() else {
            return out;
        };
        let running = s(&state, "running");
        let candidate = s(&state, "candidate");
        let st = s(&state, "state");
        let build = state["build"].clone();
        let build_state = s(&build, "state");
        let has_candidate = !candidate.is_empty() && !matches!(st.as_str(), "removed" | "reverted");
        let on_candidate = has_candidate && candidate == running;
        let built = build_state == "done";
        let installed = has_candidate;
        let baseline = state["baseline"] == true;
        let measured = state["measured"] == true;
        let finished = matches!(st.as_str(), "promoted" | "rejected");
        let done = [
            true,
            built || installed,
            baseline,
            installed,
            on_candidate || matches!(st.as_str(), "trial_requested" | "promoted"),
            measured,
            finished,
        ];
        let current = done.iter().position(|d| !d).unwrap_or(done.len());
        let mark = |i: usize| match i.cmp(&current) {
            std::cmp::Ordering::Less => Step::Done,
            std::cmp::Ordering::Equal => Step::Now,
            std::cmp::Ordering::Greater => Step::Later,
        };

        // 1. The server: what runs, what the boot loader allows.
        let mut body = vec![
            ui::pairs(
                cx,
                vec![
                    (self.tr("krRunning"), running.clone()),
                    (
                        self.tr("krCandidate"),
                        if has_candidate {
                            format!("{candidate} ({})", self.tr(&format!("krS_{st}")))
                        } else {
                            self.tr("krNoCandidate")
                        },
                    ),
                ],
            )
            .into_any_element(),
        ];
        for line in strings(&state["findings"]).into_iter().skip(1) {
            body.push(ui::muted(cx, line).into_any_element());
        }
        out.push(self.kernel_step(cx, 1, self.tr("krStep1"), mark(0), body));

        // 2. Choose the template and a name, then build.
        let templates = list(&state["templates"]);
        let picker = ui::row()
            .gap_1()
            .children(TEMPLATES.map(|p| {
                ui::button(SharedString::from(format!("kr-prof-{id}-{p}")))
                    .label(self.tr(&format!("p_{p}")))
                    .when(profile == p, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.kernel_profile.insert(id, p);
                        cx.notify();
                    }))
            }));
        let mut body = vec![
            ui::muted(cx, self.tr("krStep2Why")).into_any_element(),
            picker.into_any_element(),
        ];
        if let Some(t) = templates.iter().find(|t| s(t, "profile") == profile) {
            body.push(
                ui::pairs(
                    cx,
                    vec![
                        (self.tr("krOptions"), strings(&t["options"]).join("  ")),
                        (self.tr("krWhyT"), self.kernel_text(t, "why")),
                        (self.tr("krRisk"), self.kernel_text(t, "risk")),
                    ],
                )
                .into_any_element(),
            );
        }
        let typed_name = name_input.read(cx).value().trim().to_owned();
        let typed_version = version_input.read(cx).value().trim().to_owned();
        body.push(
            ui::row()
                .gap_2()
                .child(
                    div()
                        .w(px(150.))
                        .child(Input::new(&version_input).small()),
                )
                .child(div().w(px(230.)).child(Input::new(&name_input).small()))
                .into_any_element(),
        );
        body.push(
            ui::muted(
                cx,
                self.trf(
                    "krWillBe",
                    &[(
                        "name",
                        format!(
                            "{}-ht-{}",
                            if typed_version.is_empty() {
                                "6.12.3"
                            } else {
                                &typed_version
                            },
                            if typed_name.is_empty() {
                                profile
                            } else {
                                &typed_name
                            }
                        ),
                    )],
                ),
            )
            .text_xs()
            .into_any_element(),
        );
        let blockers = strings(&state["can_build"]);
        for b in &blockers {
            body.push(ui::callout(cx, theme.warning, b.clone()).into_any_element());
        }
        let busy = build_state == "running";
        let params_profile = profile;
        let build_button = ui::button(SharedString::from(format!("kr-build-{id}")))
            .primary()
            .label(self.tr("krBuild"))
            .disabled(busy || !blockers.is_empty() || self.m.is_busy(id, "kernel-build"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some((v, n)) = this.kernel_forms.get(&id).cloned() else {
                    return;
                };
                let (version, name) = (
                    v.read(cx).value().trim().to_owned(),
                    n.read(cx).value().trim().to_owned(),
                );
                let question = this.trf(
                    "krAskBuild",
                    &[("version", version.clone()), ("profile", params_profile.into())],
                );
                this.confirmed(
                    id,
                    "kernel-build",
                    "BUILD KERNEL",
                    json!({"profile": params_profile, "version": version, "name": name}),
                    question,
                    "kernel-state",
                    window,
                    cx,
                );
            }));
        let mut buttons = ui::row().gap_2().child(build_button);
        if busy {
            buttons = buttons.child(self.ask_danger(
                format!("kr-stop-{id}"),
                self.tr("krStop"),
                id,
                "kernel-build-stop",
                "STOP",
                json!({}),
                self.tr("krAskStop"),
                "kernel-state",
                cx,
            ));
        }
        body.push(buttons.into_any_element());
        if build_state != "none" {
            let color = match build_state.as_str() {
                "done" => theme.success,
                "failed" => theme.danger,
                _ => theme.primary,
            };
            body.push(
                ui::row()
                    .child(ui::chip(
                        color,
                        format!(
                            "{} {} {}",
                            self.tr(&format!("krB_{build_state}")),
                            s(&build, "version"),
                            s(&build, "label")
                        ),
                    ))
                    .into_any_element(),
            );
            let log = strings(&build["log"]);
            if !log.is_empty() {
                body.push(ui::pre(cx, log.join("\n")).into_any_element());
            }
        }
        out.push(self.kernel_step(cx, 2, self.tr("krStep2"), mark(1), body));

        // 3. Measure the old kernel while it still runs.
        let mut body = vec![ui::muted(cx, self.tr("krStep3Why")).into_any_element()];
        if mark(2) != Step::Later && !on_candidate {
            body.push(
                ui::row()
                    .child(self.ask_button(
                        format!("kr-base-{id}"),
                        self.tr(if baseline { "krAgain" } else { "krMeasureOld" }),
                        id,
                        "kernel-baseline",
                        "MEASURE",
                        json!({}),
                        self.tr("krAskMeasure"),
                        "kernel-state",
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        out.push(self.kernel_step(cx, 3, self.tr("krStep3"), mark(2), body));

        // 4. Install next to the old kernel.
        let mut body = vec![ui::muted(cx, self.tr("krStep4Why")).into_any_element()];
        if built && !installed {
            body.push(
                ui::row()
                    .child(self.ask_button(
                        format!("kr-install-{id}"),
                        self.tr("krInstall"),
                        id,
                        "kernel-install",
                        "INSTALL KERNEL",
                        json!({}),
                        self.tr("krAskInstall"),
                        "kernel-state",
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        out.push(self.kernel_step(cx, 4, self.tr("krStep4"), mark(3), body));

        // 5. One trial boot, then the reboot the person chooses.
        let mut body = vec![ui::muted(cx, self.tr("krStep5Why")).into_any_element()];
        if !state["trial_ready"].as_bool().unwrap_or(false) {
            body.push(ui::callout(cx, theme.warning, self.tr("krNoTrial")).into_any_element());
        }
        if installed && !on_candidate && !finished {
            let mut buttons = ui::row().gap_2();
            buttons = buttons.child(self.ask_button(
                format!("kr-trial-{id}"),
                self.tr("krTrial"),
                id,
                "kernel-trial",
                "TRIAL BOOT",
                json!({"release": candidate}),
                self.trf("krAskTrial", &[("release", candidate.clone())]),
                "kernel-state",
                cx,
            ));
            if st == "trial_requested" {
                buttons = buttons.child(self.ask_button(
                    format!("kr-reboot-{id}"),
                    self.tr("krReboot"),
                    id,
                    "reboot",
                    "REBOOT",
                    json!({}),
                    self.tr("krAskReboot"),
                    "kernel-state",
                    cx,
                ));
            }
            body.push(buttons.into_any_element());
        }
        out.push(self.kernel_step(cx, 5, self.tr("krStep5"), mark(4), body));

        // 6. Measure on the candidate.
        let mut body = vec![ui::muted(cx, self.tr("krStep6Why")).into_any_element()];
        if on_candidate && !finished {
            body.push(
                ui::row()
                    .child(self.ask_button(
                        format!("kr-measure-{id}"),
                        self.tr(if measured { "krAgain" } else { "krMeasureNew" }),
                        id,
                        "kernel-measure",
                        "MEASURE",
                        json!({}),
                        self.tr("krAskMeasure"),
                        "kernel-state",
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        out.push(self.kernel_step(cx, 6, self.tr("krStep6"), mark(5), body));

        // 7. The decision: better becomes the default, otherwise the old one stays.
        let mut body = vec![ui::muted(cx, self.tr("krStep7Why")).into_any_element()];
        for b in strings(&state["blockers"]) {
            body.push(ui::callout(cx, theme.warning, b).into_any_element());
        }
        let mut buttons = ui::row().gap_2();
        if on_candidate && measured && !finished {
            buttons = buttons.child(self.ask_button(
                format!("kr-decide-{id}"),
                self.tr("krDecide"),
                id,
                "kernel-decide",
                "MAKE DEFAULT",
                json!({}),
                self.tr("krAskDecide"),
                "kernel-state",
                cx,
            ));
        }
        if st == "promoted" {
            buttons = buttons.child(self.ask_button(
                format!("kr-revert-{id}"),
                self.tr("krRevert"),
                id,
                "kernel-revert",
                "REVERT KERNEL",
                json!({}),
                self.tr("krAskRevert"),
                "kernel-state",
                cx,
            ));
        }
        if has_candidate && !on_candidate && matches!(st.as_str(), "rejected" | "installed") {
            buttons = buttons.child(self.ask_danger(
                format!("kr-remove-{id}"),
                self.tr("krRemove"),
                id,
                "kernel-remove",
                "REMOVE KERNEL",
                json!({"release": candidate}),
                self.trf("krAskRemove", &[("release", candidate.clone())]),
                "kernel-state",
                cx,
            ));
        }
        body.push(buttons.into_any_element());
        if finished {
            body.push(
                ui::callout(
                    cx,
                    if st == "promoted" {
                        theme.success
                    } else {
                        theme.warning
                    },
                    self.tr(if st == "promoted" {
                        "krPromoted"
                    } else {
                        "krRejected"
                    }),
                )
                .into_any_element(),
            );
        }
        out.push(self.kernel_step(cx, 7, self.tr("krStep7"), mark(6), body));
        out.push(ui::muted(cx, self.tr("krLimits")).into_any_element());
        out
    }

    /// The template's reason or risk in the language of the window.
    fn kernel_text(&self, t: &Value, key: &str) -> String {
        self.tr(&format!("kt_{}_{key}", s(t, "profile")))
    }
}
