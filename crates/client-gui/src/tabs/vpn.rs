use super::*;

/// How long ago, in a few words.
fn ago(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{seconds} s"),
        60..=3599 => format!("{} min", seconds / 60),
        3600..=86399 => format!("{} h", seconds / 3600),
        _ => format!("{} d", seconds / 86400),
    }
}

impl Twc {
    fn vpn_fields(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Entity<InputState>; 3] {
        if let Some(fields) = &self.vpn_inputs {
            return fields.clone();
        }
        let host = self
            .m
            .server(id)
            .map(|s| s["host"].as_str().unwrap_or_default().to_owned())
            .unwrap_or_default();
        let (a, b) = (self.tr("vpnEndpoint"), self.tr("vpnName"));
        let fields = [
            cx.new(|cx| {
                let mut f = InputState::new(window, cx).placeholder(a);
                f.set_value(host, window, cx);
                f
            }),
            cx.new(|cx| {
                let mut f = InputState::new(window, cx).placeholder("51820");
                f.set_value("51820", window, cx);
                f
            }),
            cx.new(|cx| InputState::new(window, cx).placeholder(b)),
        ];
        self.vpn_inputs = Some(fields.clone());
        fields
    }

    /// A square of black and white modules that a phone camera reads.
    fn qr(&self, text: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modules = tw_client::qr_modules(text)?;
        let n = modules.len();
        let cell = 5.0_f32;
        let quiet = 2.0_f32;
        let side = (n as f32 + 2.0 * quiet) * cell;
        let _ = cx;
        Some(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    window.paint_quad(gpui::fill(bounds, gpui::rgb(0xffffff)));
                    for (y, row) in modules.iter().enumerate() {
                        for (x, dark) in row.iter().enumerate() {
                            if *dark {
                                let at = gpui::point(
                                    bounds.origin.x + px((x as f32 + quiet) * cell),
                                    bounds.origin.y + px((y as f32 + quiet) * cell),
                                );
                                window.paint_quad(gpui::fill(
                                    gpui::Bounds::new(at, gpui::size(px(cell), px(cell))),
                                    gpui::rgb(0x000000),
                                ));
                            }
                        }
                    }
                },
            )
            .size(px(side))
            .flex_none()
            .rounded_md()
            .into_any_element(),
        )
    }

    /// A WireGuard VPN on the server: set it up, add a device and scan it into a phone.
    pub(crate) fn vpn_card(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let [endpoint, port, name] = self.vpn_fields(id, window, cx);
        let mut body = vec![
            ui::muted(cx, self.tr("vpnNote")).into_any_element(),
            ui::row()
                .child(self.action_button(cx, id, "wg", &self.tr("f2bLoad"), json!({}), false))
                .into_any_element(),
        ];
        body.extend(self.status_for(cx, id, &["wg", "wg-setup", "wg-add", "wg-remove", "wg-off"]));
        let Some(st) = self.m.result(id, "wg").cloned() else {
            return ui::card(cx, Some(self.tr("vpnTitle")), body).into_any_element();
        };
        if st["foreign"] == true {
            body.push(ui::callout(cx, theme.warning, self.tr("vpnForeign")).into_any_element());
        } else if st["configured"] != true {
            body.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&endpoint).small()))
                    .child(div().w(px(90.)).child(Input::new(&port).small()))
                    .into_any_element(),
            );
            let (e, p) = (endpoint.clone(), port.clone());
            body.push(
                ui::button("vpn-setup")
                    .label(self.tr("vpnSetup"))
                    .disabled(self.m.is_busy(id, "wg-setup"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let host = e.read(cx).value().trim().to_owned();
                        let number: u64 = p.read(cx).value().trim().parse().unwrap_or(51820);
                        let ask = this.trf(
                            "vpnAskSetup",
                            &[("host", host.clone()), ("port", number.to_string())],
                        );
                        this.confirmed(
                            id,
                            "wg-setup",
                            "VPN",
                            json!({"endpoint": host, "port": number}),
                            ask,
                            "wg",
                            window,
                            cx,
                        );
                    }))
                    .into_any_element(),
            );
        } else {
            let up = st["running"] == true;
            body.push(
                ui::row()
                    .gap_2()
                    .child(ui::chip(
                        if up { theme.success } else { theme.warning },
                        self.tr(if up { "f2bRunning" } else { "f2bStopped" }),
                    ))
                    .child(ui::chip(
                        theme.muted_foreground,
                        format!(
                            "{}:{}",
                            s(&st, "endpoint"),
                            st["port"].as_u64().unwrap_or(0)
                        ),
                    ))
                    .child(ui::chip(theme.muted_foreground, s(&st, "address")))
                    .into_any_element(),
            );
            let peers = list(&st["peers"]);
            if peers.is_empty() {
                body.push(ui::muted(cx, self.tr("vpnNoDevices")).into_any_element());
            }
            for p in peers {
                let who = s(&p, "name");
                let seen = p["handshake_ago"].as_u64();
                let online = seen.is_some_and(|a| a < 180);
                body.push(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(div().size(px(8.)).flex_none().rounded_full().bg(if online {
                            theme.success
                        } else {
                            theme.muted_foreground.opacity(0.5)
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(format!("{who} · {}", s(&p, "ip"))),
                                )
                                .child(
                                    ui::muted(
                                        cx,
                                        match seen {
                                            Some(a) => self.trf(
                                                "vpnSeen",
                                                &[
                                                    ("ago", ago(a)),
                                                    ("rx", human(p["rx"].as_u64().unwrap_or(0))),
                                                    ("tx", human(p["tx"].as_u64().unwrap_or(0))),
                                                ],
                                            ),
                                            None => self.tr("vpnNever"),
                                        },
                                    )
                                    .text_xs(),
                                ),
                        )
                        .child(self.ask_danger(
                            format!("vpn-rm-{who}"),
                            self.tr("vpnRemove"),
                            id,
                            "wg-remove",
                            "VPN",
                            json!({"name": who}),
                            self.trf("vpnAskRemove", &[("name", who.clone())]),
                            "wg",
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            // A new device.
            let full = self.vpn_full;
            body.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&name).small()))
                    .child(
                        ui::button("vpn-full")
                            .small()
                            .when(!full, |b| b.ghost())
                            .label(self.tr("vpnFull"))
                            .tooltip(self.tr("vpnFullNote"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.vpn_full = !this.vpn_full;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            let n = name.clone();
            body.push(
                ui::button("vpn-add")
                    .label(self.tr("vpnAdd"))
                    .disabled(self.m.is_busy(id, "wg-add"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let who = n.read(cx).value().trim().to_owned();
                        let ask = this.trf("vpnAskAdd", &[("name", who.clone())]);
                        this.vpn_show = true;
                        this.confirmed(
                            id,
                            "wg-add",
                            "VPN",
                            json!({"name": who, "full_tunnel": this.vpn_full}),
                            ask,
                            "wg",
                            window,
                            cx,
                        );
                    }))
                    .into_any_element(),
            );
            body.push(
                ui::row()
                    .child(self.ask_danger(
                        format!("vpn-off-{id}"),
                        self.tr("vpnOff"),
                        id,
                        "wg-off",
                        "VPN",
                        json!({}),
                        self.tr("vpnAskOff"),
                        "wg",
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        // The file of the device just added: shown here, with its code for a phone.
        if self.vpn_show
            && let Some(job) = self.m.job(id, "wg-add").cloned()
            && let Ok(made) = serde_json::from_str::<Value>(&outcome(&job))
        {
            let config = s(&made, "config");
            let copy = config.clone();
            let mut shown = vec![
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(self.trf("vpnReady", &[("name", s(&made, "name"))]))
                    .into_any_element(),
                ui::muted(cx, self.tr("vpnReadyNote"))
                    .text_xs()
                    .into_any_element(),
            ];
            let mut row = h_flex().w_full().gap_4().items_start();
            if let Some(code) = self.qr(&config, cx) {
                row = row.child(code);
            }
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .rounded_lg()
                    .bg(theme.foreground.opacity(0.04))
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.foreground)
                    .child(config),
            );
            shown.push(row.into_any_element());
            shown.push(
                ui::row()
                    .child(
                        ui::button("vpn-copy")
                            .label(self.tr("vpnCopy"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy.clone(),
                                ));
                            })),
                    )
                    .child(
                        ui::button("vpn-hide")
                            .ghost()
                            .label(self.tr("vpnHide"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.vpn_show = false;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            body.push(
                v_flex()
                    .w_full()
                    .gap_2()
                    .p_4()
                    .rounded_xl()
                    .bg(theme.primary.opacity(0.08))
                    .children(shown)
                    .into_any_element(),
            );
        }
        ui::card(cx, Some(self.tr("vpnTitle")), body).into_any_element()
    }
}
