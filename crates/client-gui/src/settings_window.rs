//! Settings in a window of their own: categories on the left, what can be set on the right.
use crate::{Twc, menus, themes, ui, updater};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme as _, Root,
    button::ButtonVariants as _,
    setting::{SettingField, SettingGroup, SettingItem, SettingPage, Settings},
    v_flex,
};
use tw_client::{
    i18n::{Lang, t},
    state,
};

struct SettingsView {
    owner: Entity<Twc>,
    page: usize,
}

impl Twc {
    /// Opens the settings window on a page, or brings the open one forward.
    pub fn open_settings(&mut self, page: usize, cx: &mut Context<Self>) {
        if let Some(open) = self.settings_window
            && open
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let owner = cx.entity();
        let title: SharedString = self.tr("settings").into();
        let options = WindowOptions {
            window_min_size: Some(size(px(640.), px(420.))),
            window_bounds: Some(gpui::WindowBounds::centered(
                None,
                size(px(820.), px(560.)),
                cx,
            )),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title),
                ..Default::default()
            }),
            ..Default::default()
        };
        // Outside this update: the new window reads what is being changed here.
        cx.defer(move |cx| {
            cx.open_window(options, move |window, cx| {
                let handle = window.window_handle();
                owner.update(cx, |this, _| this.settings_window = Some(handle));
                let view = cx.new(|cx| {
                    cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                    SettingsView { owner, page }
                });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach();
        });
    }

    pub fn set_language(&mut self, lang: Lang, cx: &mut Context<Self>) {
        self.m.lang = lang;
        self.prefs.language = match lang {
            Lang::En => 2,
            _ => 1,
        };
        self.prefs.save(&state::config_dir());
        menus::set(lang, cx);
        cx.notify();
    }
}

type Read = fn(&Twc) -> String;
type Write = fn(&mut Twc, &str, &mut Context<Twc>);

/// A dropdown that reads and writes one value kept by the main window.
fn choice(
    owner: &Entity<Twc>,
    options: Vec<(SharedString, SharedString)>,
    read: Read,
    write: Write,
) -> SettingField<SharedString> {
    let (get, set) = (owner.clone(), owner.clone());
    SettingField::scrollable_dropdown(
        options,
        move |cx: &App| read(get.read(cx)).into(),
        move |value: SharedString, cx: &mut App| {
            set.update(cx, |this, cx| write(this, &value, cx));
        },
    )
}

/// An on/off switch.
fn switch(
    owner: &Entity<Twc>,
    read: fn(&Twc) -> bool,
    write: fn(&mut Twc, bool, &mut Context<Twc>),
) -> SettingField<bool> {
    let (get, set) = (owner.clone(), owner.clone());
    SettingField::switch(
        move |cx: &App| read(get.read(cx)),
        move |value: bool, cx: &mut App| {
            set.update(cx, |this, cx| write(this, value, cx));
        },
    )
}

fn options(list: &[(&str, String)]) -> Vec<(SharedString, SharedString)> {
    list.iter()
        .map(|(value, label)| (value.to_string().into(), label.clone().into()))
        .collect()
}

/// The fonts on offer, after "the usual one".
fn fonts(names: Vec<&'static str>, usual: String) -> Vec<(SharedString, SharedString)> {
    std::iter::once((SharedString::default(), usual.into()))
        .chain(names.into_iter().map(|n| (n.into(), n.into())))
        .collect()
}

fn sizes(list: &[u32]) -> Vec<(SharedString, SharedString)> {
    list.iter()
        .map(|n| (n.to_string().into(), format!("{n} px").into()))
        .collect()
}

impl Twc {
    /// Keeps a changed setting and shows it at once.
    fn keep(&mut self, cx: &mut Context<Self>) {
        self.prefs.save(&state::config_dir());
        themes::apply(&self.prefs, cx);
        cx.notify();
    }
}

/// Free content on a page.
fn block(build: impl Fn(&App) -> AnyElement + 'static) -> SettingItem {
    SettingItem::render(move |_, _, cx| build(cx))
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.clone();
        let lang = owner.read(cx).m.lang;
        let text = |key: &str| SharedString::from(t(lang, key));

        let general = SettingPage::new(text("stGeneral"))
            .icon(ui::icon("settings", 16., cx.theme().foreground))
            .default_open(true)
            .group(
                SettingGroup::new()
                    .item(SettingItem::new(
                        text("stLanguage"),
                        choice(
                            &owner,
                            options(&[("ru", "Русский".into()), ("en", "English".into())]),
                            |this| this.m.lang.code().to_owned(),
                            |this, value, cx| this.set_language(Lang::from_code(value), cx),
                        ),
                    ))
                    .item(
                        SettingItem::new(
                            text("stPreload"),
                            switch(
                                &owner,
                                |this| !this.prefs.no_preload,
                                |this, on, cx| {
                                    this.prefs.no_preload = !on;
                                    this.keep(cx);
                                },
                            ),
                        )
                        .description(text("stPreloadNote")),
                    ),
            );

        let (text_fonts, code_fonts) = themes::installed_fonts(cx);
        let usual = t(lang, "stUsualFont");
        let themes_list: Vec<(SharedString, SharedString)> = themes::THEMES
            .iter()
            .map(|p| (p.id.into(), p.name.into()))
            .collect();
        let owner_reset = owner.clone();
        let reset_label = t(lang, "stReset");
        let look = SettingPage::new(text("stLook"))
            .icon(ui::icon("palette", 16., cx.theme().foreground))
            .group(
                SettingGroup::new()
                    .title(text("stColours"))
                    .item(SettingItem::new(
                        text("stTheme"),
                        choice(
                            &owner,
                            themes_list,
                            |this| themes::chosen(&this.prefs.theme).id.to_owned(),
                            |this, value, cx| {
                                this.prefs.theme = value.to_owned();
                                this.keep(cx);
                            },
                        ),
                    )),
            )
            .group(
                SettingGroup::new()
                    .title(text("stInterface"))
                    .item(SettingItem::new(
                        text("stFont"),
                        choice(
                            &owner,
                            fonts(text_fonts, usual.clone()),
                            |this| this.prefs.font.clone(),
                            |this, value, cx| {
                                this.prefs.font = value.to_owned();
                                this.keep(cx);
                            },
                        ),
                    ))
                    .item(
                        SettingItem::new(
                            text("stText"),
                            choice(
                                &owner,
                                sizes(&[11, 12, 13, 14, 15, 16, 18]),
                                |this| match this.prefs.text_size {
                                    0 => themes::TEXT_SIZE.to_string(),
                                    n => n.to_string(),
                                },
                                |this, value, cx| {
                                    this.prefs.text_size = value.parse().unwrap_or(0);
                                    this.keep(cx);
                                },
                            ),
                        )
                        .description(text("stTextNote")),
                    ),
            )
            .group(
                SettingGroup::new()
                    .title(text("stCode"))
                    .item(SettingItem::new(
                        text("stFont"),
                        choice(
                            &owner,
                            fonts(code_fonts, usual),
                            |this| this.prefs.code_font.clone(),
                            |this, value, cx| {
                                this.prefs.code_font = value.to_owned();
                                this.keep(cx);
                            },
                        ),
                    ))
                    .item(SettingItem::new(
                        text("stSize"),
                        choice(
                            &owner,
                            sizes(&[11, 12, 13, 14, 15, 16, 18, 20]),
                            |this| (themes::code_size(&this.prefs) as u32).to_string(),
                            |this, value, cx| {
                                this.prefs.code_size = value.parse().unwrap_or(0);
                                this.keep(cx);
                            },
                        ),
                    )),
            )
            .group(SettingGroup::new().item(block(move |_| {
                let owner = owner_reset.clone();
                ui::row()
                    .child(
                        crate::ui::pill("look-reset")
                            .cursor_pointer()
                            .label(reset_label.clone())
                            .on_click(move |_, _, cx| {
                                owner.update(cx, |this, cx| {
                                    this.prefs.theme.clear();
                                    this.prefs.font.clear();
                                    this.prefs.code_font.clear();
                                    this.prefs.text_size = 0;
                                    this.prefs.code_size = 0;
                                    this.prefs.sidebar_width = 0;
                                    this.keep(cx);
                                })
                            }),
                    )
                    .into_any_element()
            })));

        // Updates: looked for on their own unless switched off, and on request.
        let state_now = owner.read(cx).update.state();
        let status = match &state_now {
            updater::State::Idle => t(lang, "upIdle"),
            updater::State::Checking => t(lang, "upChecking"),
            updater::State::UpToDate => t(lang, "upToDate"),
            updater::State::Available(v) | updater::State::Ready { version: v, .. } => {
                tw_client::i18n::tf(lang, "updateNew", &[("v", v.clone())])
            }
            updater::State::Loading(v) => {
                tw_client::i18n::tf(lang, "updateLoading", &[("v", v.clone())])
            }
            updater::State::Installing(v) => {
                tw_client::i18n::tf(lang, "updateInstalling", &[("v", v.clone())])
            }
            updater::State::Failed(e) => {
                tw_client::i18n::tf(lang, "updateFailed", &[("e", e.clone())])
            }
        };
        let newer = state_now.newer().is_some();
        let busy = matches!(state_now, updater::State::Checking);
        let (owner_check, owner_install) = (owner.clone(), owner.clone());
        let (check_label, now_label) = (t(lang, "upCheck"), t(lang, "updateNow"));
        let current = format!("HostTuner {}", env!("CARGO_PKG_VERSION"));
        let updates = SettingPage::new(text("stUpdates"))
            .icon(ui::icon("refresh-cw", 16., cx.theme().foreground))
            .group(
                SettingGroup::new()
                    .item(
                        SettingItem::new(
                            text("upAuto"),
                            switch(
                                &owner,
                                |this| !this.prefs.manual_updates,
                                |this, on, cx| {
                                    this.prefs.manual_updates = !on;
                                    this.update
                                        .auto
                                        .store(on, std::sync::atomic::Ordering::Relaxed);
                                    this.keep(cx);
                                },
                            ),
                        )
                        .description(text("upAutoNote")),
                    )
                    .item(block(move |cx| {
                        let (check, install) = (owner_check.clone(), owner_install.clone());
                        let mut buttons = ui::row().child(
                            crate::ui::pill("up-check")
                                .cursor_pointer()
                                .label(check_label.clone())
                                .loading(busy)
                                .on_click(move |_, _, cx| {
                                    check.update(cx, |this, cx| {
                                        this.update_later = None;
                                        this.update.check();
                                        cx.notify();
                                    })
                                }),
                        );
                        if newer {
                            buttons = buttons.child(
                                crate::ui::pill("up-now")
                                    .cursor_pointer()
                                    .primary()
                                    .label(now_label.clone())
                                    .on_click(move |_, window, cx| {
                                        install
                                            .update(cx, |this, cx| this.install_update(window, cx))
                                    }),
                            );
                        }
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(ui::text(cx, current.clone()))
                            .child(ui::muted(cx, status.clone()))
                            .child(buttons)
                            .into_any_element()
                    })),
            );

        let support_note = t(lang, "supportLong");
        let support_label = t(lang, "mnSupport");
        let support = SettingPage::new(text("mnSupport"))
            .icon(ui::icon("circle-dollar-sign", 16., cx.theme().success))
            .group(SettingGroup::new().item(block(move |cx| {
                v_flex()
                    .w_full()
                    .gap_3()
                    .items_start()
                    .child(ui::icon("circle-dollar-sign", 40., cx.theme().success))
                    .child(ui::text(cx, support_note.clone()))
                    .child(
                        crate::ui::pill("support-open")
                            .cursor_pointer()
                            .primary()
                            .label(support_label.clone())
                            .on_click(|_, _, cx| cx.open_url(menus::SUPPORT)),
                    )
                    .into_any_element()
            })));

        let notify = SettingPage::new(text("notifyTitle"))
            .icon(ui::icon("bell", 16., cx.theme().foreground))
            .group(
                SettingGroup::new().item(
                    SettingItem::new(
                        text("stEvery"),
                        choice(
                            &owner,
                            options(&[
                                ("0", t(lang, "notifyOff")),
                                ("15", t(lang, "notify15")),
                                ("60", t(lang, "notify60")),
                                ("360", t(lang, "notify360")),
                            ]),
                            |this| this.prefs.notify_minutes.to_string(),
                            |this, value, cx| {
                                this.prefs.notify_minutes = value.parse().unwrap_or(0);
                                this.prefs.save(&state::config_dir());
                                cx.notify();
                            },
                        ),
                    )
                    .description(text("notifyWhat")),
                ),
            );

        let binaries: Vec<String> = owner.read(cx).m.data["binaries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                let place = b["path"]
                    .as_str()
                    .or(b["error"].as_str())
                    .map_or_else(|| t(lang, "missing"), str::to_owned);
                format!("{}: {place}", b["arch"].as_str().unwrap_or_default())
            })
            .collect();
        let hint = t(lang, "binariesHint");
        let folder = state::config_dir().display().to_string();
        let folder_title = t(lang, "stFolder");
        let (folder_note, open_label) = (t(lang, "stFolderNote"), t(lang, "stOpenFolder"));
        let programs = SettingPage::new(text("binaries"))
            .icon(ui::icon("server", 16., cx.theme().foreground))
            .group(SettingGroup::new().item(block(move |cx| {
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(ui::pre(cx, binaries.join("\n")))
                    .child(ui::muted(cx, hint.clone()))
                    .into_any_element()
            })))
            .group(
                SettingGroup::new()
                    .title(folder_title)
                    .item(block(move |cx| {
                        let open = folder.clone();
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(ui::pre(cx, folder.clone()))
                            .child(ui::muted(cx, folder_note.clone()))
                            .child(
                                ui::row().child(
                                    crate::ui::pill("open-folder")
                                        .cursor_pointer()
                                        .label(open_label.clone())
                                        .on_click(move |_, _, cx| {
                                            cx.reveal_path(std::path::Path::new(&open))
                                        }),
                                ),
                            )
                            .into_any_element()
                    })),
            );

        let about_note = t(lang, "stAboutNote");
        let links = [
            (
                "mnGuide",
                format!("{}/blob/main/docs/guide.md", menus::PROJECT),
            ),
            ("stReleases", format!("{}/releases", menus::PROJECT)),
            ("mnReport", format!("{}/issues/new", menus::PROJECT)),
        ]
        .map(|(key, url)| (key, t(lang, key), url));
        let about = SettingPage::new(text("stAbout"))
            .icon(ui::icon("info", 16., cx.theme().foreground))
            .group(SettingGroup::new().item(block(move |cx| {
                let mut buttons = ui::row().flex_wrap();
                for (key, label, url) in links.clone() {
                    buttons = buttons.child(
                        crate::ui::pill(key)
                            .cursor_pointer()
                            .label(label)
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(ui::text(
                        cx,
                        format!("HostTuner {}", env!("CARGO_PKG_VERSION")),
                    ))
                    .child(ui::muted(cx, about_note.clone()))
                    .child(buttons)
                    .into_any_element()
            })));

        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                Settings::new("settings")
                    .sidebar_width(px(210.))
                    .default_selected_index(gpui_component::setting::SelectIndex {
                        page_ix: self.page,
                        group_ix: None,
                    })
                    .pages([general, look, notify, programs, updates, support, about]),
            )
    }
}
