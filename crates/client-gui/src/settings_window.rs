//! Settings in a window of their own: categories on the left, what can be set on the right.
use crate::{Twc, menus, ui};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme as _, Root,
    button::Button,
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

/// A dropdown that reads and writes one value kept by the main window.
fn choice(
    owner: &Entity<Twc>,
    options: Vec<(&'static str, String)>,
    read: fn(&Twc) -> String,
    write: fn(&mut Twc, &str, &mut Context<Twc>),
) -> SettingField<SharedString> {
    let (get, set) = (owner.clone(), owner.clone());
    SettingField::dropdown(
        options
            .into_iter()
            .map(|(value, label)| (value.into(), label.into()))
            .collect(),
        move |cx: &App| read(get.read(cx)).into(),
        move |value: SharedString, cx: &mut App| {
            set.update(cx, |this, cx| write(this, &value, cx));
        },
    )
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
                            vec![("ru", "Русский".into()), ("en", "English".into())],
                            |this| this.m.lang.code().to_owned(),
                            |this, value, cx| this.set_language(Lang::from_code(value), cx),
                        ),
                    ))
                    .item(
                        SettingItem::new(
                            text("stText"),
                            choice(
                                &owner,
                                vec![
                                    ("14", t(lang, "stSmall")),
                                    ("16", t(lang, "stNormal")),
                                    ("18", t(lang, "stLarge")),
                                ],
                                |this| match this.prefs.text_size {
                                    0 => "16".to_owned(),
                                    n => n.to_string(),
                                },
                                |this, value, cx| {
                                    this.prefs.text_size = value.parse().unwrap_or(16);
                                    this.prefs.save(&state::config_dir());
                                    crate::apply_text_size(this.prefs.text_size, cx);
                                    cx.refresh_windows();
                                    cx.notify();
                                },
                            ),
                        )
                        .description(text("stTextNote")),
                    ),
            );

        let notify = SettingPage::new(text("notifyTitle"))
            .icon(ui::icon("bell", 16., cx.theme().foreground))
            .group(
                SettingGroup::new().item(
                    SettingItem::new(
                        text("stEvery"),
                        choice(
                            &owner,
                            vec![
                                ("0", t(lang, "notifyOff")),
                                ("15", t(lang, "notify15")),
                                ("60", t(lang, "notify60")),
                                ("360", t(lang, "notify360")),
                            ],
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
                        ui::pre(cx, folder.clone()).into_any_element()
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
            ("mnSupport", menus::SUPPORT.to_owned()),
        ]
        .map(|(key, url)| (key, t(lang, key), url));
        let about = SettingPage::new(text("stAbout"))
            .icon(ui::icon("info", 16., cx.theme().foreground))
            .group(SettingGroup::new().item(block(move |cx| {
                let mut buttons = ui::row().flex_wrap();
                for (key, label, url) in links.clone() {
                    buttons = buttons.child(
                        Button::new(key)
                            .label(label)
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(ui::text(
                        cx,
                        format!("Tunewright {}", env!("CARGO_PKG_VERSION")),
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
                    .pages([general, notify, programs, about]),
            )
    }
}
