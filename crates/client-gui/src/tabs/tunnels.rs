use super::*;
use tw_client::tunnels::{self, Kind, Saved};

impl Twc {
    fn tunnel_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> [Entity<InputState>; 3] {
        if let Some(fields) = &self.tunnel_inputs {
            return fields.clone();
        }
        let (a, b, c) = (self.tr("tnBind"), self.tr("tnHost"), self.tr("tnPort"));
        let fields = [
            cx.new(|cx| InputState::new(window, cx).placeholder(a)),
            cx.new(|cx| InputState::new(window, cx).placeholder(b)),
            cx.new(|cx| InputState::new(window, cx).placeholder(c)),
        ];
        self.tunnel_inputs = Some(fields.clone());
        fields
    }

    /// SSH tunnels of a server: kept in a list, each started and stopped with a button.
    pub(crate) fn tunnels_card(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let fields = self.tunnel_fields(window, cx);
        let mut body = vec![ui::muted(cx, self.tr("tnNote")).into_any_element()];
        let mine: Vec<Saved> = self
            .prefs
            .tunnels
            .iter()
            .filter(|t| t.server == id)
            .cloned()
            .collect();
        if mine.is_empty() {
            body.push(ui::muted(cx, self.tr("tnNone")).into_any_element());
        }
        for t in mine {
            let up = tunnels::is_running(t.id);
            let tid = t.id;
            let kind = match t.kind {
                Kind::Local => self.tr("tnLocal"),
                Kind::Remote => self.tr("tnRemote"),
                Kind::Dynamic => self.tr("tnDynamic"),
            };
            let toggle = ui::button(SharedString::from(format!("tn-go-{tid}")))
                .label(self.tr(if up { "tnStop" } else { "tnStart" }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if tunnels::is_running(tid) {
                        tunnels::stop(tid);
                        this.tunnel_error = None;
                    } else if let Some(t) = this.prefs.tunnels.iter().find(|t| t.id == tid).cloned()
                    {
                        this.tunnel_error = this
                            .m
                            .app
                            .target_of(t.server)
                            .and_then(|target| tunnels::start(&t, &target))
                            .err();
                    }
                    cx.notify();
                }));
            let remove = ui::button(SharedString::from(format!("tn-rm-{tid}")))
                .ghost()
                .label("✕")
                .on_click(cx.listener(move |this, _, _, cx| {
                    tunnels::stop(tid);
                    this.prefs.tunnels.retain(|t| t.id != tid);
                    this.prefs.save(&tw_client::state::config_dir());
                    cx.notify();
                }));
            body.push(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(if up { theme.success } else { theme.muted_foreground.opacity(0.5) }),
                    )
                    .child(ui::chip(theme.muted_foreground, kind))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(t.describe()),
                    )
                    .child(toggle)
                    .child(remove)
                    .into_any_element(),
            );
        }
        if let Some(error) = self.tunnel_error.clone() {
            body.push(ui::banner(cx, error, true).into_any_element());
        }
        // A new one: the kind, then the ports and the address.
        let mut kinds = ui::row().gap_1();
        for (kind, key) in [
            (Kind::Local, "tnLocal"),
            (Kind::Remote, "tnRemote"),
            (Kind::Dynamic, "tnDynamic"),
        ] {
            let chosen = self.tunnel_kind == kind;
            kinds = kinds.child(
                ui::button(SharedString::from(format!("tn-kind-{key}")))
                    .small()
                    .when(!chosen, |b| b.ghost())
                    .label(self.tr(key))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tunnel_kind = kind;
                        cx.notify();
                    })),
            );
        }
        let kind = self.tunnel_kind;
        let hint = match kind {
            Kind::Local => "tnHintLocal",
            Kind::Remote => "tnHintRemote",
            Kind::Dynamic => "tnHintDynamic",
        };
        body.push(kinds.into_any_element());
        body.push(ui::muted(cx, self.tr(hint)).text_xs().into_any_element());
        let [bind, host, port] = fields.clone();
        body.push(
            h_flex()
                .w_full()
                .gap_2()
                .child(div().w(px(130.)).child(Input::new(&bind).small()))
                .when(kind != Kind::Dynamic, |d| {
                    d.child(div().flex_1().child(Input::new(&host).small()))
                        .child(div().w(px(110.)).child(Input::new(&port).small()))
                })
                .into_any_element(),
        );
        body.push(
            ui::button("tn-add")
                .label(self.tr("tnAdd"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let text = |f: &Entity<InputState>, cx: &mut Context<Self>| {
                        f.read(cx).value().trim().to_owned()
                    };
                    let (b, h, p) = (text(&bind, cx), text(&host, cx), text(&port, cx));
                    let made = Saved {
                        id: u64::from_str_radix(&tw_client::random_hex(6), 16).unwrap_or(1),
                        server: id,
                        kind: this.tunnel_kind,
                        bind_port: b.parse().unwrap_or(0),
                        host: h,
                        port: p.parse().unwrap_or(0),
                    };
                    match made.problem() {
                        Some(problem) => this.tunnel_error = Some(problem.to_owned()),
                        None => {
                            this.tunnel_error = None;
                            this.prefs.tunnels.push(made);
                            this.prefs.save(&tw_client::state::config_dir());
                            for f in [&bind, &host, &port] {
                                f.update(cx, |f, cx| f.set_value("", window, cx));
                            }
                        }
                    }
                    cx.notify();
                }))
                .into_any_element(),
        );
        ui::card(cx, Some(self.tr("tnTitle")), body).into_any_element()
    }
}
