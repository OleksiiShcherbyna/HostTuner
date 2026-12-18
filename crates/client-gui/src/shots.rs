//! Only in builds made for pictures (`--features shots`): opens the window on the page named
//! by `TWC_SHOW`, past the welcome screen. Nothing of this is in the program people get.
use crate::{TABS, Twc};
use gpui::{Context, Window};

use crate::dialogs;

impl Twc {
    pub fn show_for_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(what) = std::env::var("TWC_SHOW") else {
            return;
        };
        self.signed_in = true;
        let (what, rest) = what.split_once(':').unwrap_or((what.as_str(), ""));
        if what == "settings" {
            let page = rest.parse().unwrap_or(0);
            cx.spawn_in(window, async move |view, cx| {
                let _ = view.update_in(cx, |this, _, cx| this.open_settings(page, cx));
            })
            .detach();
            return;
        }
        if what == "add" {
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let _ = view.update_in(cx, |this, window, cx| {
                    dialogs::ServerForm::open(this, None, window, cx)
                });
            })
            .detach();
            return;
        }
        if let Some(tab) = TABS.iter().position(|t| *t == what) {
            self.tab = tab;
        }
        // `security:cis`: the CIS check is run, as a click on "Check" would.
        if what == "security" && rest == "cis" {
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(8))
                    .await;
                let _ = view.update_in(cx, |this, window, cx| {
                    if let Some(id) = this.selected {
                        this.act(id, "compliance", serde_json::json!({}), window, cx);
                    }
                });
            })
            .detach();
        }
        self.term_full = rest == "full";
    }
}

/// `TWC_SHOW=monitor:map`: only the network picture, with the window of a container open.
pub fn map_only(tw: &mut Twc, id: u64, cx: &mut Context<Twc>) -> Option<gpui::AnyElement> {
    if std::env::var("TWC_SHOW").ok()?.as_str() != "monitor:map" {
        return None;
    }
    // Made-up readings for the made-up containers, so that the window has a graph.
    if let Some(series) = tw.series.get_mut(&id) {
        for (k, name) in ["web", "api", "postgres", "proxy"].iter().enumerate() {
            let h = series.link_history.entry((*name).to_owned()).or_default();
            h.clear();
            for i in 0..90 {
                let t = i as f64 / 6. + k as f64;
                let base = [940_000., 120_000., 88_000., 310_000.][k];
                h.push_back((
                    base * 0.3 * (1.2 + t.sin() * 0.6 + (t * 2.7).cos() * 0.2),
                    base * (0.6 + (t * 0.8).sin() * 0.35 + (t * 3.1).sin() * 0.1),
                ));
            }
        }
    }
    tw.net_view.entry(id).or_default().open("web");
    tw.net_map_card(id, cx)
}

/// The container this runs in has no Docker: a few made-up containers make the picture
/// worth looking at.
pub fn demo_links(real: &[crate::monitor::LinkRate]) -> Vec<crate::monitor::LinkRate> {
    use crate::monitor::LinkRate;
    let mut out = real.to_vec();
    let mut add =
        |name: &str, image: &str, nets: &[(&str, &str)], ports: &str, rx: f64, tx: f64| {
            out.push(LinkRate {
                name: name.into(),
                kind: "container".into(),
                network: nets[0].0.into(),
                up: true,
                rx,
                tx,
                rx_total: (rx * 86_400.) as u64,
                tx_total: (tx * 86_400.) as u64,
                image: image.into(),
                started: "2026-12-10T08:14:09Z".into(),
                networks: nets
                    .iter()
                    .map(|(n, ip)| ((*n).into(), (*ip).into()))
                    .collect(),
                ports: ports.into(),
                project: if nets[0].0 == "monitoring" {
                    "observability"
                } else {
                    "shop"
                }
                .into(),
            })
        };
    add(
        "proxy",
        "caddy:2-alpine",
        &[("host", "")],
        "",
        52_000.,
        310_000.,
    );
    add(
        "web",
        "shop/web:4.2",
        &[("frontend", "172.20.0.3"), ("backend", "172.21.0.4")],
        "443/tcp->443",
        180_000.,
        940_000.,
    );
    add(
        "api",
        "shop/api:4.2",
        &[("frontend", "172.20.0.4"), ("backend", "172.21.0.5")],
        "8080/tcp->8080",
        96_000.,
        120_000.,
    );
    add(
        "api-worker",
        "shop/api:4.2",
        &[("backend", "172.21.0.6")],
        "",
        12_000.,
        9_000.,
    );
    add(
        "postgres",
        "postgres:16",
        &[("backend", "172.21.0.2")],
        "",
        41_000.,
        88_000.,
    );
    add(
        "redis",
        "redis:7-alpine",
        &[("backend", "172.21.0.3")],
        "",
        6_200.,
        5_100.,
    );
    add(
        "grafana",
        "grafana/grafana:11",
        &[("monitoring", "172.22.0.2")],
        "3000/tcp->3000",
        800.,
        2_400.,
    );
    add(
        "prometheus",
        "prom/prometheus:v3",
        &[("monitoring", "172.22.0.3")],
        "",
        9_000.,
        1_200.,
    );
    out
}
