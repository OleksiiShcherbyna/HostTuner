//! The first screen: register once, sign in at every start, then the window opens.
//! The left half is the picture, the right half the form.
use crate::Twc;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement, Render, StatefulInteractiveElement as _, Styled, StyledImage as _,
    Window, div, ease_out_quint, linear_color_stop, linear_gradient, px, relative, rgb, rgba,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tw_client::{
    account,
    i18n::{Lang, t, tf},
};

pub struct Welcome {
    owner: Entity<Twc>,
    lang: Lang,
    dir: PathBuf,
    /// No account yet: the form registers instead of signing in.
    registering: bool,
    login: Entity<InputState>,
    password: Entity<InputState>,
    repeat: Entity<InputState>,
    error: Option<String>,
    forgot: bool,
    remember: bool,
    art: std::sync::Arc<gpui::Image>,
    fails: u32,
    locked_until: Option<Instant>,
}

impl Welcome {
    pub fn new(
        owner: Entity<Twc>,
        lang: Lang,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let registering = !account::exists(&dir);
        let saved = account::login(&dir).unwrap_or_default();
        let input = |window: &mut Window,
                     cx: &mut Context<Self>,
                     text: String,
                     masked: bool,
                     hint: String| {
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(masked)
                    .placeholder(hint)
                    .default_value(text)
            });
            cx.subscribe_in(
                &state,
                window,
                |this: &mut Self, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.submit(window, cx),
                        // The strength bar and the Caps Lock note follow each key.
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    }
                },
            )
            .detach();
            state
        };
        let login = input(window, cx, saved.clone(), false, String::new());
        let password = input(window, cx, String::new(), true, String::new());
        let repeat = input(window, cx, String::new(), true, String::new());
        // The cursor is where the person types next.
        let first = if saved.is_empty() { &login } else { &password };
        first.update(cx, |state, cx| state.focus(window, cx));
        Self {
            owner,
            lang,
            dir,
            registering,
            login,
            password,
            repeat,
            error: None,
            forgot: false,
            remember: false,
            art: std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../assets/welcome.png").to_vec(),
            )),
            fails: 0,
            locked_until: None,
        }
    }

    fn switch_language(&mut self, lang: Lang, cx: &mut Context<Self>) {
        self.lang = lang;
        self.error = None;
        self.owner.update(cx, |twc, cx| twc.set_language(lang, cx));
        cx.notify();
    }

    fn text(&self, input: &Entity<InputState>, cx: &gpui::App) -> String {
        input.read(cx).value().to_string()
    }

    fn fail(&mut self, key: &str, cx: &mut Context<Self>) {
        self.error = Some(t(self.lang, key));
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let login = self.text(&self.login, cx);
        let password = self.text(&self.password, cx);
        if let Some(until) = self.locked_until
            && Instant::now() < until
        {
            let left = (until - Instant::now()).as_secs() + 1;
            self.error = Some(tf(self.lang, "waitSeconds", &[("n", left.to_string())]));
            cx.notify();
            return;
        }
        let result = if self.registering {
            let repeat = self.text(&self.repeat, cx);
            account::register(&self.dir, &login, &password, &repeat)
        } else {
            account::verify(&self.dir, &login, &password).map_err(str::to_owned)
        };
        match result {
            Ok(()) => {
                if self.remember {
                    // Failing to keep it only means the form returns next time.
                    let _ = account::remember(&self.dir);
                }
                self.owner.update(cx, |twc, cx| twc.enter(window, cx));
            }
            Err(key) => {
                if !self.registering {
                    // 1, 2, 4 … 30 seconds after each wrong answer from the third on.
                    self.fails += 1;
                    if self.fails >= 3 {
                        let wait = (1u64 << (self.fails - 3).min(5)).min(30);
                        self.locked_until = Some(Instant::now() + Duration::from_secs(wait));
                    }
                    self.password
                        .update(cx, |s, cx| s.set_value("", window, cx));
                }
                self.fail(&key, cx);
            }
        }
    }
}

/// Three sliders on a gradient tile: the same picture as the application icon.
fn logo(size: f32) -> gpui::Div {
    let bar = |knob: f32| {
        let w = size * 0.56;
        div()
            .relative()
            .w(px(w))
            .h(px(size * 0.16))
            .child(
                div()
                    .absolute()
                    .top(px(size * 0.06))
                    .w(px(w))
                    .h(px(size * 0.04))
                    .rounded_full()
                    .bg(rgba(0xffffff66)),
            )
            .child(
                div()
                    .absolute()
                    .left(px((w - size * 0.16) * knob))
                    .size(px(size * 0.16))
                    .rounded_full()
                    .bg(rgb(0xffffff)),
            )
    };
    div()
        .size(px(size))
        .rounded(px(size * 0.24))
        .bg(linear_gradient(
            135.,
            linear_color_stop(rgb(0x6366f1), 0.),
            linear_color_stop(rgb(0x06b6d4), 1.),
        ))
        .shadow_lg()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(size * 0.1))
        .child(bar(0.7))
        .child(bar(0.25))
        .child(bar(0.55))
}

/// 0 to 4: length, and a mix of lower case, upper case, digits and other signs.
fn strength(password: &str) -> usize {
    let n = password.chars().count();
    if n == 0 {
        return 0;
    }
    let kinds = [
        password.chars().any(|c| c.is_lowercase()),
        password.chars().any(|c| c.is_uppercase()),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_alphanumeric()),
    ]
    .iter()
    .filter(|k| **k)
    .count();
    match (n, kinds) {
        (..8, _) => 1,
        (8..12, 1..=2) => 2,
        (8..12, _) => 3,
        (_, 1) => 2,
        (_, 2) => 3,
        _ => 4,
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let registering = self.registering;
        let accent = rgb(0x818cf8);

        let feature = |key: &str| {
            h_flex()
                .gap_3()
                .items_center()
                .child(div().size(px(8.)).rounded_full().bg(accent).shadow_sm())
                .child(div().text_color(rgba(0xe5e7ebdd)).child(t(lang, key)))
        };

        // The picture fills the left half; the name is above it, the promise below it.
        let art = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x0b1026))
            .child(
                gpui::img(self.art.clone())
                    .absolute()
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover),
            )
            // A dark veil at the foot, so the words stay readable on the grid.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w_full()
                    .h(relative(0.6))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x05081e00), 0.),
                        linear_color_stop(rgba(0x05081eb0), 1.),
                    )),
            )
            .child(
                h_flex()
                    .absolute()
                    .left_10()
                    .top_8()
                    .gap_3()
                    .items_center()
                    .child(logo(44.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .child(t(lang, "welcomeTitle")),
                    ),
            )
            .child(
                v_flex()
                    .absolute()
                    .left_10()
                    .bottom_10()
                    .right(relative(0.55))
                    .gap_4()
                    .child(
                        div()
                            .max_w(px(420.))
                            .text_size(px(20.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .child(t(lang, "welcomeTag")),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                feature("featOne").with_animation(
                                    "feat-1",
                                    Animation::new(Duration::from_millis(900))
                                        .with_easing(ease_out_quint()),
                                    |d, t| d.opacity(t).ml(px(-24. * (1. - t))),
                                ),
                            )
                            .child(
                                feature("featTwo").with_animation(
                                    "feat-2",
                                    Animation::new(Duration::from_millis(1200))
                                        .with_easing(ease_out_quint()),
                                    |d, t| d.opacity(t).ml(px(-24. * (1. - t))),
                                ),
                            )
                            .child(
                                feature("featThree").with_animation(
                                    "feat-3",
                                    Animation::new(Duration::from_millis(1500))
                                        .with_easing(ease_out_quint()),
                                    |d, t| d.opacity(t).ml(px(-24. * (1. - t))),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgba(0xa5b4fcb3))
                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                    ),
            );

        // The form: on the dark part right of the slanted edge of the picture.
        let teal = rgb(0x2dd4bf);
        let muted = cx.theme().muted_foreground;
        let (title, sub, button) = if registering {
            ("register", "registerSub", "registerButton")
        } else {
            ("signIn", "signInSub", "signInButton")
        };
        let labelled = |label: String, input: &Entity<InputState>, icon: &str, toggle: bool| {
            let field = Input::new(input)
                .large()
                .prefix(crate::ui::icon(icon, 16., muted));
            v_flex()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(muted)
                        .child(label.to_uppercase()),
                )
                .child(if toggle { field.mask_toggle() } else { field })
        };
        let mut form = v_flex()
            .w_full()
            .gap_5()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(30.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(0xf8fafc))
                            .child(t(lang, title)),
                    )
                    .child(div().text_sm().text_color(muted).child(t(lang, sub))),
            )
            .child(labelled(t(lang, "login"), &self.login, "user", false))
            .child(labelled(
                t(lang, "passwordLabel"),
                &self.password,
                "lock",
                true,
            ));
        if registering {
            let level = strength(&self.text(&self.password, cx));
            let colour = [
                cx.theme().border,
                cx.theme().danger,
                cx.theme().warning,
                cx.theme().success,
                cx.theme().success,
            ][level];
            let word = [
                "",
                "strengthWeak",
                "strengthFair",
                "strengthGood",
                "strengthStrong",
            ][level];
            form =
                form.child(
                    v_flex()
                        .gap_1()
                        .child(h_flex().gap_1().children((1..=4).map(|i| {
                            div().flex_1().h(px(4.)).rounded_full().bg(if i <= level {
                                colour
                            } else {
                                cx.theme().border
                            })
                        })))
                        .child(div().h(px(16.)).text_xs().text_color(colour).child(
                            if level == 0 {
                                String::new()
                            } else {
                                t(lang, word)
                            },
                        )),
                );
            form = form.child(labelled(
                t(lang, "repeatPassword"),
                &self.repeat,
                "lock",
                true,
            ));
        }
        if window.capslock().on {
            form = form.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(crate::ui::icon(
                        "arrow-big-up-dash",
                        14.,
                        cx.theme().warning,
                    ))
                    .child(t(lang, "capsOn")),
            );
        }
        if let Some(error) = &self.error {
            form = form.child(crate::ui::banner(cx, error.clone(), true));
        }
        let remember = gpui_component::checkbox::Checkbox::new("welcome-remember")
            .cursor_pointer()
            .label(t(lang, "rememberMe"))
            .checked(self.remember)
            .on_click(cx.listener(|this, v: &bool, _, cx| {
                this.remember = *v;
                cx.notify();
            }));
        let forgot = (!registering).then(|| {
            crate::ui::pill("welcome-forgot")
                .cursor_pointer()
                .ghost()
                .small()
                .text_color(teal)
                .label(t(lang, "forgot"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.forgot = !this.forgot;
                    cx.notify();
                }))
        });
        form = form.child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(remember)
                .children(forgot),
        );
        form = form.child(
            div()
                .id("welcome-go-wrap")
                .w_full()
                .rounded_full()
                .border_1()
                .border_color(teal)
                .child(
                    crate::ui::pill("welcome-go")
                        .cursor_pointer()
                        .primary()
                        .large()
                        .w_full()
                        .rounded_full()
                        .label(t(lang, button).to_uppercase())
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                ),
        );
        if !registering && self.forgot {
            let path = account::file(&self.dir).display().to_string();
            form = form.child(crate::ui::callout(
                cx,
                cx.theme().primary,
                tf(lang, "forgotText", &[("path", path)]),
            ));
        }
        form = form.child(
            div()
                .text_xs()
                .text_center()
                .text_color(muted)
                .child(t(lang, "accountNote")),
        );

        let lang_pill = |code: Lang, label: &'static str| {
            let on = lang == code;
            crate::ui::pill(label)
                .cursor_pointer()
                .small()
                .when(on, |b| b.outline())
                .when(!on, |b| b.ghost())
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.switch_language(code, cx)))
        };
        let switcher = h_flex()
            .absolute()
            .top_5()
            .right_6()
            .gap_1()
            .child(lang_pill(Lang::Ru, "RU"))
            .child(lang_pill(Lang::En, "EN"));
        let panel = div()
            .id("welcome-form")
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(relative(0.42))
            .min_w(px(460.))
            .flex()
            .items_center()
            .justify_center()
            .px_10()
            .child(
                div()
                    .id("welcome-scroll")
                    .w_full()
                    .max_w(px(400.))
                    .max_h_full()
                    .overflow_y_scroll()
                    .py_8()
                    .child(form)
                    .with_animation(
                        "welcome-form-in",
                        Animation::new(Duration::from_millis(700)).with_easing(ease_out_quint()),
                        |d, delta| d.opacity(delta).mt(px(28. * (1. - delta))),
                    ),
            );

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .text_color(cx.theme().foreground)
            .child(art)
            .child(panel)
            .child(switcher)
    }
}
