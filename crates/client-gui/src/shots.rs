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
