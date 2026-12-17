//! Colour themes, fonts and text sizes of the window.
use gpui::{App, Hsla, SharedString, px};
use gpui_component::{Theme, ThemeMode};
use std::time::Duration;
use tw_client::watch::Prefs;

/// The usual sizes of the interface and of the terminal and editor.
pub const TEXT_SIZE: u32 = 13;
pub const CODE_SIZE: u32 = 13;

pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    dark: bool,
    background: u32,
    panel: u32,
    border: u32,
    hover: u32,
    foreground: u32,
    quiet: u32,
    accent: u32,
    danger: u32,
    warning: u32,
    success: u32,
}

macro_rules! palette {
    ($id:literal, $name:literal, $dark:literal, $bg:literal, $panel:literal, $border:literal,
     $hover:literal, $fg:literal, $quiet:literal, $accent:literal, $danger:literal,
     $warning:literal, $success:literal) => {
        Palette {
            id: $id,
            name: $name,
            dark: $dark,
            background: $bg,
            panel: $panel,
            border: $border,
            hover: $hover,
            foreground: $fg,
            quiet: $quiet,
            accent: $accent,
            danger: $danger,
            warning: $warning,
            success: $success,
        }
    };
}

/// The first is the one used until another is chosen.
pub const THEMES: [Palette; 12] = [
    palette!(
        "hosttuner",
        "HostTuner",
        true,
        0x27272c,
        0x1f1f23,
        0x35353b,
        0x303036,
        0xd9dbe0,
        0x8b8d98,
        0x74c4be,
        0xe39a9a,
        0xe3c996,
        0x98cfae
    ),
    palette!(
        "one-dark", "One Dark", true, 0x282c34, 0x2f343e, 0x363c46, 0x3b414d, 0xdce0e5, 0x878a98,
        0x74ade8, 0xd07277, 0xdec184, 0xa1c181
    ),
    palette!(
        "dracula", "Dracula", true, 0x282a36, 0x21222c, 0x44475a, 0x383a4a, 0xf8f8f2, 0x9aa0bf,
        0xbd93f9, 0xff5555, 0xf1fa8c, 0x50fa7b
    ),
    palette!(
        "nord", "Nord", true, 0x2e3440, 0x3b4252, 0x434c5e, 0x4c566a, 0xeceff4, 0xa3adc2, 0x88c0d0,
        0xd9737d, 0xebcb8b, 0xa3be8c
    ),
    palette!(
        "tokyo-night",
        "Tokyo Night",
        true,
        0x1a1b26,
        0x1f2335,
        0x2f3449,
        0x292e42,
        0xc0caf5,
        0x7a84ad,
        0x7aa2f7,
        0xf7768e,
        0xe0af68,
        0x9ece6a
    ),
    palette!(
        "catppuccin",
        "Catppuccin Mocha",
        true,
        0x1e1e2e,
        0x181825,
        0x313244,
        0x45475a,
        0xcdd6f4,
        0x9399b2,
        0x89b4fa,
        0xf38ba8,
        0xf9e2af,
        0xa6e3a1
    ),
    palette!(
        "gruvbox",
        "Gruvbox Dark",
        true,
        0x282828,
        0x32302f,
        0x504945,
        0x45403d,
        0xebdbb2,
        0xa89984,
        0x83a598,
        0xfb4934,
        0xfabd2f,
        0xb8bb26
    ),
    palette!(
        "monokai", "Monokai", true, 0x272822, 0x1e1f1c, 0x49483e, 0x3e3d32, 0xf8f8f2, 0xa59f85,
        0x66d9ef, 0xf92672, 0xe6db74, 0xa6e22e
    ),
    palette!(
        "solarized-dark",
        "Solarized Dark",
        true,
        0x002b36,
        0x073642,
        0x15505c,
        0x0d4450,
        0xd3ddd9,
        0x839496,
        0x268bd2,
        0xdc322f,
        0xb58900,
        0x859900
    ),
    palette!(
        "one-light",
        "One Light",
        false,
        0xfafafa,
        0xf0f0f1,
        0xdbdbdc,
        0xe5e5e6,
        0x2b2d33,
        0x696c77,
        0x2f6fd0,
        0xc93c37,
        0x986801,
        0x3f8a3e
    ),
    palette!(
        "github-light",
        "GitHub Light",
        false,
        0xffffff,
        0xf6f8fa,
        0xd0d7de,
        0xeaeef2,
        0x1f2328,
        0x59636e,
        0x0969da,
        0xcf222e,
        0x9a6700,
        0x1a7f37
    ),
    palette!(
        "solarized-light",
        "Solarized Light",
        false,
        0xfdf6e3,
        0xeee8d5,
        0xd9d2bd,
        0xe4ddc8,
        0x3c4f56,
        0x657b83,
        0x1f6fa8,
        0xc42b28,
        0x8a6800,
        0x657300
    ),
];

/// Fonts offered when the computer has them.
const TEXT_FONTS: [&str; 14] = [
    "Inter",
    "SF Pro Text",
    "Helvetica Neue",
    "Avenir Next",
    "Segoe UI",
    "Roboto",
    "Ubuntu",
    "Open Sans",
    "Noto Sans",
    "DejaVu Sans",
    "Arial",
    "Verdana",
    "Trebuchet MS",
    "Georgia",
];
const CODE_FONTS: [&str; 14] = [
    "JetBrains Mono",
    "Fira Code",
    "SF Mono",
    "Menlo",
    "Monaco",
    "Cascadia Code",
    "Consolas",
    "Source Code Pro",
    "Hack",
    "IBM Plex Mono",
    "Ubuntu Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Courier New",
];

/// (text fonts, code fonts) of the offered ones that are installed.
pub fn installed_fonts(cx: &App) -> (Vec<&'static str>, Vec<&'static str>) {
    let all = cx.text_system().all_font_names();
    let has = |name: &&str| all.iter().any(|n| n == name);
    (
        TEXT_FONTS.into_iter().filter(|n| has(n)).collect(),
        CODE_FONTS.into_iter().filter(|n| has(n)).collect(),
    )
}

pub fn chosen(id: &str) -> &'static Palette {
    THEMES.iter().find(|p| p.id == id).unwrap_or(&THEMES[0])
}

pub fn code_size(prefs: &Prefs) -> f32 {
    match prefs.code_size {
        0 => CODE_SIZE as f32,
        n => n.clamp(9, 28) as f32,
    }
}

/// Puts the chosen colours, fonts and sizes on every window.
pub fn apply(prefs: &Prefs, cx: &mut App) {
    let palette = chosen(&prefs.theme);
    // First the mode: it brings its own defaults, and the colours of code with them.
    let mode = if palette.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    crate::ui::LIGHT.store(!palette.dark, std::sync::atomic::Ordering::Relaxed);
    let text = match prefs.text_size {
        0 => TEXT_SIZE,
        n => n.clamp(10, 24),
    };
    let (font, mono) = (prefs.font.clone(), prefs.code_font.clone());
    let code = code_size(prefs);
    // Through `update`, so that the colours reach the tokens the buttons and inputs paint with.
    Theme::update(cx, move |t| {
        colours(t, palette);
        t.font_size = px(text as f32);
        t.mono_font_size = px(code - 1.);
        if !font.is_empty() {
            t.font_family = SharedString::from(font.clone());
        }
        if !mono.is_empty() {
            t.mono_font_family = SharedString::from(mono.clone());
        }
    });
    scrollbars(palette, cx);
    cx.refresh_windows();
}

/// Thin bars in the colour of quiet text: they come when something is scrolled or pointed at,
/// and fade away after.
fn scrollbars(p: &Palette, cx: &mut App) {
    use gpui_base::{ScrollbarEntrance, ScrollbarMode, ScrollbarMotion, ScrollbarStyles};
    let quiet: Hsla = gpui::rgb(p.quiet).into();
    let (rest, held) = (quiet.opacity(0.35), quiet.opacity(0.65));
    let clear = gpui::transparent_black();
    gpui_base::Theme::global_mut(cx).scrollbar = gpui_base::ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Scrolling)
        .with_motion(
            ScrollbarMotion::default()
                .with_idle(Duration::from_millis(900))
                .with_enter(Duration::from_millis(200))
                .with_exit(Duration::from_millis(600))
                .with_expand(Duration::from_millis(200))
                .with_entrance(ScrollbarEntrance::Fade),
        )
        .with_styles(
            ScrollbarStyles::default()
                .track(|s| s.bg(clear))
                .track_hover(|s| s.bg(clear))
                .track_active(|s| s.bg(clear))
                .thumb(|s| s.bg(rest).width(px(4.)).inset(px(3.)).radius(px(2.)))
                .thumb_hover(|s| s.bg(held).width(px(6.)).inset(px(2.)).radius(px(3.)))
                .thumb_active(|s| s.bg(held).width(px(6.)).inset(px(2.)).radius(px(3.))),
        );
}

fn colours(t: &mut Theme, p: &Palette) {
    let c = |hex: u32| -> Hsla { gpui::rgb(hex).into() };
    t.radius = px(8.);
    t.radius_lg = px(12.);
    let on_accent = if p.dark { c(p.background) } else { c(0xffffff) };
    let lighter = |hex: u32| c(hex).opacity(0.85);
    let k = &mut t.colors;
    k.background = c(p.background);
    k.foreground = c(p.foreground);
    k.border = c(p.border);
    k.input = c(p.border);
    k.muted = c(p.panel);
    k.muted_foreground = c(p.quiet);
    k.popover = c(p.panel);
    k.popover_foreground = c(p.foreground);
    k.primary = c(p.accent);
    k.primary_hover = lighter(p.accent);
    k.primary_active = c(p.accent);
    k.primary_foreground = on_accent;
    k.secondary = c(p.panel);
    k.secondary_hover = c(p.hover);
    k.secondary_active = c(p.border);
    k.secondary_foreground = c(p.foreground);
    k.accent = c(p.hover);
    k.accent_foreground = c(p.foreground);
    k.danger = c(p.danger);
    k.danger_foreground = on_accent;
    k.warning = c(p.warning);
    k.success = c(p.success);
    k.link = c(p.accent);
    k.ring = c(p.accent).opacity(0.6);
    k.selection = c(p.accent).opacity(0.25);
    k.list_active = c(p.border);
    k.list_hover = c(p.hover);
    k.sidebar = c(p.panel);
    k.sidebar_foreground = c(p.foreground);
    k.sidebar_border = c(p.border);
    k.sidebar_accent = c(p.hover);
    k.title_bar = c(p.panel);
    k.title_bar_border = c(p.border);
    k.tab_bar = c(p.panel);
    k.tab = c(p.panel);
    k.tab_foreground = c(p.quiet);
    k.tab_active = c(p.background);
    k.tab_active_foreground = c(p.foreground);
    k.button_primary = c(p.accent);
    k.button_primary_hover = lighter(p.accent);
    k.button_primary_active = c(p.accent);
    k.button_primary_foreground = on_accent;
    k.button = c(p.background).opacity(0.0);
    k.button_hover = c(p.hover);
    k.button_active = c(p.hover);
    k.button_foreground = c(p.foreground);
    k.button_secondary = c(p.background).opacity(0.0);
    k.button_secondary_hover = c(p.hover);
    k.button_secondary_active = c(p.hover);
    k.button_secondary_foreground = c(p.foreground);
    k.button_danger = c(p.danger);
    k.button_danger_hover = lighter(p.danger);
    k.button_danger_active = c(p.danger);
    k.button_danger_foreground = on_accent;
    k.button_success = c(p.success);
    k.button_success_hover = lighter(p.success);
    k.button_success_active = c(p.success);
    k.button_success_foreground = on_accent;
    k.button_warning = c(p.warning);
    k.button_warning_hover = lighter(p.warning);
    k.button_warning_active = c(p.warning);
    k.button_warning_foreground = on_accent;
}
