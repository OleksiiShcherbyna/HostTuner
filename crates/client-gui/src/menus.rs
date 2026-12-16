//! The menu bar: the system one on a Mac, the same inside the window elsewhere.
use crate::{
    OpenPalette, Twc,
    terminal_tab::{TerminalBackTab, TerminalPalette, TerminalTab},
};
use gpui::{AnyWindowHandle, App, Entity, KeyBinding, Menu, MenuItem, OsAction};
use gpui_component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use tw_client::i18n::{Lang, t};

gpui::actions!(
    twc,
    [
        OpenSettings,
        AddServer,
        NewCategory,
        CheckServer,
        CheckAll,
        ShowFleet,
        OpenGuide,
        ReportProblem,
        SupportProject,
        Quit,
    ]
);

pub const PROJECT: &str = "https://github.com/OleksiiShcherbyna/tunewright";
pub const SUPPORT: &str = "https://patreon.com/Tunewright";

/// (Re)builds the menus, in the language of the window.
pub fn set(lang: Lang, cx: &mut App) {
    let item = |key: &str| t(lang, key);
    let menus = || {
        vec![
            Menu::new("Tunewright").items([
                MenuItem::action(item("mnSettings"), OpenSettings),
                MenuItem::separator(),
                MenuItem::action(item("mnQuit"), Quit),
            ]),
            Menu::new(item("mnFile")).items([
                MenuItem::action(item("mnAddServer"), AddServer),
                MenuItem::action(item("catNew"), NewCategory),
            ]),
            Menu::new(item("mnEdit")).items([
                MenuItem::os_action(item("mnUndo"), Undo, OsAction::Undo),
                MenuItem::os_action(item("mnRedo"), Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action(item("mnCut"), Cut, OsAction::Cut),
                MenuItem::os_action(item("mnCopy"), Copy, OsAction::Copy),
                MenuItem::os_action(item("mnPaste"), Paste, OsAction::Paste),
                MenuItem::os_action(item("mnSelectAll"), SelectAll, OsAction::SelectAll),
            ]),
            Menu::new(item("mnView")).items([
                MenuItem::action(item("mnFind"), OpenPalette),
                MenuItem::action(item("fleet"), ShowFleet),
            ]),
            Menu::new(item("mnServer")).items([
                MenuItem::action(item("check"), CheckServer),
                MenuItem::action(item("mnCheckAll"), CheckAll),
            ]),
            Menu::new(item("mnHelp")).items([
                MenuItem::action(item("mnGuide"), OpenGuide),
                MenuItem::action(item("mnReport"), ReportProblem),
                MenuItem::action(item("mnSupport"), SupportProject),
            ]),
        ]
    };
    cx.set_menus(menus());
    gpui_component::GlobalState::global_mut(cx)
        .set_app_menus(menus().into_iter().map(Menu::owned).collect());
}

/// Keys, and what each entry of the menu does. The entries work from either window.
pub fn bind(view: Entity<Twc>, window: AnyWindowHandle, cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-k", OpenPalette, None),
        KeyBinding::new("ctrl-k", OpenPalette, Some("!Terminal")),
        // In the terminal these belong to the server.
        KeyBinding::new("ctrl-k", TerminalPalette, Some("Terminal")),
        KeyBinding::new("tab", TerminalTab, Some("Terminal")),
        KeyBinding::new("shift-tab", TerminalBackTab, Some("Terminal")),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    // Done after the key or click is over: the window is busy until then.
    macro_rules! on {
        ($action:ty, $body:expr) => {{
            let view = view.clone();
            cx.on_action(move |_: &$action, cx: &mut App| {
                let view = view.clone();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            let run: fn(&mut Twc, &mut gpui::Window, &mut gpui::Context<Twc>) =
                                $body;
                            run(this, window, cx);
                        })
                    });
                });
            });
        }};
    }
    use crate::dialogs::Command;
    on!(OpenSettings, |this, _, cx| this.open_settings(0, cx));
    on!(AddServer, |this, window, cx| {
        window.activate_window();
        this.command(Command::AddServer, window, cx)
    });
    on!(NewCategory, |this, window, cx| {
        window.activate_window();
        this.ask_category(None, window, cx)
    });
    on!(CheckServer, |this, window, cx| this.command(
        Command::Check,
        window,
        cx
    ));
    on!(CheckAll, |this, window, cx| this.command(
        Command::CheckAll,
        window,
        cx
    ));
    on!(ShowFleet, |this, window, cx| this.command(
        Command::Fleet,
        window,
        cx
    ));
    cx.on_action(|_: &OpenGuide, cx| cx.open_url(&format!("{PROJECT}/blob/main/docs/guide.md")));
    cx.on_action(|_: &ReportProblem, cx| cx.open_url(&format!("{PROJECT}/issues/new")));
    cx.on_action(|_: &SupportProject, cx| cx.open_url(SUPPORT));
    cx.on_action(|_: &Quit, cx| cx.quit());
}
