//! Only in builds made for pictures (`--features shots`): opens the window on the page named
//! by `TWC_SHOW`, past the welcome screen. Nothing of this is in the program people get.
use crate::{TABS, Twc};
use gpui::{Context, Window};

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
        if let Some(tab) = TABS.iter().position(|t| *t == what) {
            self.tab = tab;
        }
        self.term_full = rest == "full";
    }
}

/// `TWC_SHOW=monitor:map`: only the network picture, with the window of the server open.
pub fn map_only(tw: &mut Twc, id: u64, cx: &mut Context<Twc>) -> Option<gpui::AnyElement> {
    if std::env::var("TWC_SHOW").ok()?.as_str() != "monitor:map" {
        return None;
    }
    tw.net_view.entry(id).or_default().open("server");
    tw.net_map_card(id, cx)
}

/// The container this runs in has no Docker: a few made-up containers make the picture
/// worth looking at.
pub fn demo_links(real: &[crate::monitor::LinkRate]) -> Vec<crate::monitor::LinkRate> {
    use crate::monitor::LinkRate;
    let mut out = real.to_vec();
    let mut add = |name: &str, network: &str, rx: f64, tx: f64| {
        out.push(LinkRate {
            name: name.into(),
            kind: "container".into(),
            network: network.into(),
            up: true,
            rx,
            tx,
            ..LinkRate::default()
        })
    };
    add("proxy", "host", 52_000., 310_000.);
    add("web", "frontend", 180_000., 940_000.);
    add("api", "frontend", 96_000., 120_000.);
    add("api-worker", "backend", 12_000., 9_000.);
    add("postgres", "backend", 41_000., 88_000.);
    add("redis", "backend", 6_200., 5_100.);
    add("grafana", "monitoring", 800., 2_400.);
    add("prometheus", "monitoring", 9_000., 1_200.);
    out
}
