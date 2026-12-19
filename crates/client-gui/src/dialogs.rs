//! The dialogs: a confirmation that asks for typed words, a plain question, and the server form.
//! Each is a small view of its own, opened with `open_dialog`.
use crate::{Twc, ui};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, WindowExt as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use serde_json::{Value, json};
use tw_client::i18n::{Lang, t, tf};

/// What a dialog says above its buttons.
pub enum Block {
    Heading(String),
    Text(String),
    Muted(String),
    Pre(String),
    Banner(String),
    Error(String),
    /// The names of the servers it concerns.
    Servers(Vec<String>),
}

/// What happens when the person agrees, with the words they typed.
pub type Done = Box<dyn FnOnce(&mut Twc, Vec<String>, &mut Window, &mut Context<Twc>)>;

pub struct Panel {
    owner: Entity<Twc>,
    lang: Lang,
    blocks: Vec<Block>,
    words: Vec<(String, Entity<InputState>)>,
    ok_label: Option<String>,
    danger: bool,
    done: Option<Done>,
}

impl Panel {
    /// Opens a dialog. With `words`, nothing happens until every one is typed exactly.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        twc: &Twc,
        title: String,
        blocks: Vec<Block>,
        words: &[&str],
        ok_label: Option<String>,
        danger: bool,
        done: Option<Done>,
        window: &mut Window,
        cx: &mut Context<Twc>,
    ) {
        let owner = cx.entity();
        let lang = twc.m.lang;
        let panel = cx.new(|cx| {
            let inputs: Vec<(String, Entity<InputState>)> = words
                .iter()
                .map(|w| {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    cx.subscribe_in(
                        &input,
                        window,
                        |this: &mut Panel, _, event: &InputEvent, window, cx| match event {
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter { .. } => this.accept(window, cx),
                            _ => {}
                        },
                    )
                    .detach();
                    ((*w).to_owned(), input)
                })
                .collect();
            Panel {
                owner,
                lang,
                blocks,
                words: inputs,
                ok_label,
                danger,
                done,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title.clone()).w(px(640.)).child(panel.clone())
        });
    }

    fn matches(&self, cx: &gpui::App) -> bool {
        self.words
            .iter()
            .all(|(word, input)| input.read(cx).value().trim() == word)
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.matches(cx) {
            return;
        }
        let words: Vec<String> = self.words.iter().map(|(w, _)| w.clone()).collect();
        let Some(done) = self.done.take() else { return };
        window.close_dialog(cx);
        self.owner
            .update(cx, |twc, tcx| done(twc, words, window, tcx));
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Room for the title, the boxes and the buttons; the rest scrolls above them.
        let room = f32::from(window.viewport_size().height) - 330. - 70. * self.words.len() as f32;
        let lang = self.lang;
        let blocks = self.blocks.iter().map(|block| match block {
            Block::Heading(s) => ui::heading(cx, s.clone()).into_any_element(),
            Block::Text(s) => ui::text(cx, s.clone()).into_any_element(),
            Block::Muted(s) => ui::muted(cx, s.clone()).into_any_element(),
            Block::Pre(s) => ui::pre(cx, s.clone()).into_any_element(),
            Block::Banner(s) => ui::banner(cx, s.clone(), false).into_any_element(),
            Block::Error(s) => ui::banner(cx, s.clone(), true).into_any_element(),
            Block::Servers(names) => ui::row()
                .child(ui::muted(cx, format!("{}:", t(lang, "onServers"))))
                .children(names.iter().map(|n| ui::badge("", n.clone())))
                .into_any_element(),
        });
        let accent = cx.theme().primary;
        let words = self.words.iter().enumerate().map(|(i, (word, input))| {
            // The word to type is a link: one click puts it into the box.
            let fill = {
                let (word, input) = (word.clone(), input.clone());
                move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                    input.update(cx, |input, cx| input.set_value(word.clone(), window, cx));
                }
            };
            v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(ui::text(
                            cx,
                            tf(lang, "typeWord", &[("word", String::new())])
                                .trim_end()
                                .to_string(),
                        ))
                        .child(
                            div()
                                .id(("fill-word", i))
                                .cursor_pointer()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(accent.opacity(0.5))
                                .text_color(accent)
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .hover(|d| d.bg(accent.opacity(0.15)))
                                .tooltip({
                                    let hint = t(lang, "clickToFill");
                                    move |window, cx| {
                                        gpui_component::tooltip::Tooltip::new(hint.clone())
                                            .build(window, cx)
                                    }
                                })
                                .child(word.clone())
                                .on_click(fill),
                        ),
                )
                .child(Input::new(input))
        });
        let ready = self.matches(cx);
        let mut ok = crate::ui::pill("panel-ok")
            .cursor_pointer()
            .label(self.ok_label.clone().unwrap_or_else(|| t(lang, "doIt")))
            .disabled(!ready)
            .on_click(cx.listener(|this, _, window, cx| this.accept(window, cx)));
        ok = if self.danger {
            ok.danger()
        } else {
            ok.outline()
        };
        let mut buttons = h_flex().gap_2().justify_end();
        buttons = buttons.child(
            crate::ui::pill("panel-cancel")
                .cursor_pointer()
                .label(t(
                    lang,
                    if self.done.is_some() {
                        "cancel"
                    } else {
                        "close"
                    },
                ))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        if self.done.is_some() {
            buttons = buttons.child(ok);
        }
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .id("panel-body")
                    .max_h(px(room.max(120.)))
                    .overflow_y_scrollbar()
                    .child(v_flex().gap_3().children(blocks)),
            )
            .children(words)
            .child(
                div()
                    .pt_4()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(buttons),
            )
    }
}

/// The form for adding a server or changing one.
pub struct ServerForm {
    owner: Entity<Twc>,
    lang: Lang,
    id: Option<u64>,
    auth: String,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    key_path: Entity<InputState>,
    passphrase: Entity<InputState>,
    sudo_password: Entity<InputState>,
    group: Entity<InputState>,
    jump: Entity<InputState>,
    categories: Vec<String>,
    error: Option<String>,
    has_password: bool,
    remember: bool,
}

impl ServerForm {
    pub fn open(twc: &Twc, server: Option<&Value>, window: &mut Window, cx: &mut Context<Twc>) {
        let owner = cx.entity();
        let lang = twc.m.lang;
        let value = |key: &str| {
            server
                .and_then(|s| s[key].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let id = server.and_then(|s| s["id"].as_u64());
        let auth = server
            .and_then(|s| s["auth"].as_str())
            .unwrap_or("password")
            .to_owned();
        let has_password = server.is_some_and(|s| s["has_password"] == true);
        // On for a new server, as it was chosen for one that exists.
        let remember = server.is_none_or(|s| s["remember"] == true);
        let categories = twc.m.app.categories();
        let port = server
            .and_then(|s| s["port"].as_u64())
            .map(|p| p.to_string())
            .unwrap_or_default();
        let user = if server.is_some() {
            value("user")
        } else {
            "root".into()
        };
        let form = cx.new(|cx| {
            let plain =
                |window: &mut Window, cx: &mut Context<ServerForm>, text: String, hint: &str| {
                    cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(hint.to_owned())
                            .default_value(text)
                    })
                };
            let secret = |window: &mut Window, cx: &mut Context<ServerForm>, hint: String| {
                cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(hint))
            };
            ServerForm {
                owner,
                lang,
                id,
                auth,
                name: plain(window, cx, value("name"), ""),
                host: plain(window, cx, value("host"), "203.0.113.10"),
                port: plain(window, cx, port, "22"),
                user: plain(window, cx, user, "root"),
                password: secret(
                    window,
                    cx,
                    if has_password {
                        t(lang, "keepPassword")
                    } else {
                        String::new()
                    },
                ),
                key_path: plain(window, cx, value("key_path"), "~/.ssh/id_ed25519"),
                passphrase: secret(window, cx, String::new()),
                sudo_password: secret(window, cx, String::new()),
                group: plain(window, cx, value("group"), ""),
                jump: plain(window, cx, value("jump"), "ops@bastion.example:22"),
                categories,
                error: None,
                has_password,
                remember,
            }
        });
        let title = if server.is_some() {
            t(lang, "edit")
        } else {
            t(lang, "add").replace("+ ", "")
        };
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title.clone()).w(px(540.)).child(form.clone())
        });
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut request = json!({
            "name": text(&self.name), "host": text(&self.host), "port": text(&self.port),
            "user": text(&self.user), "auth": self.auth, "password": text(&self.password),
            "key_path": text(&self.key_path), "passphrase": text(&self.passphrase),
            "sudo_password": text(&self.sudo_password), "group": text(&self.group),
            "jump": text(&self.jump), "remember": self.remember,
        });
        if let Some(id) = self.id {
            request["id"] = json!(id);
        }
        let saved = self
            .owner
            .update(cx, |twc, tcx| twc.save_server(&request, window, tcx));
        match saved {
            Ok(()) => window.close_dialog(cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn field(&self, cx: &gpui::App, key: &str, input: &Entity<InputState>) -> gpui::Div {
        v_flex()
            .gap_1p5()
            .child(ui::label_case(cx, t(self.lang, key)))
            .child(Input::new(input))
    }
}

impl Render for ServerForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let user_is_root = self.user.read(cx).value().trim() == "root";
        let auth_button = |value: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let mut b = crate::ui::pill(value)
                .cursor_pointer()
                .label(t(lang, label))
                .small();
            if self.auth == value {
                b = b.outline();
            }
            b.on_click(cx.listener(move |this, _, _, cx| {
                this.auth = value.to_owned();
                cx.notify();
            }))
        };
        let mut form = v_flex()
            .gap_3()
            .child(self.field(cx, "name", &self.name))
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(self.field(cx, "address", &self.host)))
                    .child(div().w(px(120.)).child(self.field(cx, "port", &self.port))),
            )
            .child(self.field(cx, "user", &self.user))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(ui::label_case(cx, t(lang, "auth")))
                    .child(
                        ui::row()
                            .child(auth_button("password", "byPassword", cx))
                            .child(auth_button("key", "byKey", cx))
                            .child(auth_button("agent", "byAgent", cx)),
                    ),
            );
        if self.auth == "password" {
            form = form.child(self.field(cx, "password", &self.password));
        }
        if self.auth == "key" {
            form = form
                .child(self.field(cx, "keyPath", &self.key_path))
                .child(self.field(cx, "passphrase", &self.passphrase));
        }
        // Through another server first (reached by key or agent).
        form = form.child(self.field(cx, "jumpHost", &self.jump));
        if !user_is_root {
            let key = if self.auth == "password" {
                "sudoPassword"
            } else {
                "sudoPasswordKey"
            };
            form = form.child(self.field(cx, key, &self.sudo_password));
        }
        form = form.child(
            ui::row()
                .child(
                    gpui_component::checkbox::Checkbox::new("remember-secrets")
                        .cursor_pointer()
                        .checked(self.remember)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.remember = *on;
                            cx.notify();
                        })),
                )
                .child(div().text_sm().child(t(lang, "rememberSecrets"))),
        );
        form = form.child(self.field(cx, "group", &self.group));
        if !self.categories.is_empty() {
            let mut chips = ui::row().gap_1().flex_wrap();
            for name in self.categories.clone() {
                let value = name.clone();
                chips = chips.child(
                    crate::ui::pill(gpui::SharedString::from(format!("form-cat-{name}")))
                        .cursor_pointer()
                        .xsmall()
                        .label(name)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let value = value.clone();
                            this.group
                                .update(cx, |input, cx| input.set_value(value, window, cx));
                        })),
                );
            }
            form = form.child(chips);
        }
        form = form.child(ui::muted(cx, t(lang, "memoryOnly")));
        if let Some(error) = &self.error {
            form = form.child(ui::banner(cx, error.clone(), true));
        }
        let _ = self.has_password;
        form.child(
            h_flex()
                .gap_2()
                .justify_end()
                .pt_4()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    crate::ui::pill("form-cancel")
                        .cursor_pointer()
                        .label(t(lang, "cancel"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    crate::ui::pill("form-save")
                        .cursor_pointer()
                        .outline()
                        .label(t(lang, "save"))
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
        )
        .text_color(cx.theme().foreground)
    }
}

/// What a line of the command palette does.
#[derive(Clone)]
pub enum Command {
    Server(u64),
    Tab(usize),
    Check,
    CheckAll,
    AddServer,
    Fleet,
    Language(&'static str),
}

/// The command palette: type a few letters, press Enter. It finds servers, tabs and actions.
pub struct Palette {
    owner: Entity<Twc>,
    input: Entity<InputState>,
    entries: Vec<(String, Command)>,
}

impl Palette {
    pub fn open(twc: &Twc, window: &mut Window, cx: &mut Context<Twc>) {
        let owner = cx.entity();
        let mut entries: Vec<(String, Command)> = Vec::new();
        for s in twc.m.servers() {
            if let Some(id) = s["id"].as_u64() {
                entries.push((
                    format!(
                        "{}  {}",
                        s["name"].as_str().unwrap_or_default(),
                        s["host"].as_str().unwrap_or_default()
                    ),
                    Command::Server(id),
                ));
            }
        }
        for (i, key) in crate::TABS.iter().enumerate() {
            entries.push((t(twc.m.lang, &format!("t_{key}")), Command::Tab(i)));
        }
        entries.push((t(twc.m.lang, "check"), Command::Check));
        entries.push((
            format!("{} ({})", t(twc.m.lang, "check"), t(twc.m.lang, "all")),
            Command::CheckAll,
        ));
        entries.push((t(twc.m.lang, "fleetTitle"), Command::Fleet));
        entries.push((t(twc.m.lang, "add").replace("+ ", ""), Command::AddServer));
        entries.push(("Русский".into(), Command::Language("ru")));
        entries.push(("English".into(), Command::Language("en")));
        let palette = cx.new(|cx| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("⌘K"));
            cx.subscribe_in(
                &input,
                window,
                |this: &mut Palette, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        if let Some(first) = this.matching(cx).into_iter().next() {
                            this.run(first.1, window, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            )
            .detach();
            Palette {
                owner,
                input,
                entries,
            }
        });
        let focus = palette.read(cx).input.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("").w(px(520.)).child(palette.clone())
        });
        focus.update(cx, |i, cx| i.focus(window, cx));
    }

    fn matching(&self, cx: &gpui::App) -> Vec<(String, Command)> {
        let query = self.input.read(cx).value().to_lowercase();
        self.entries
            .iter()
            .filter(|(label, _)| {
                let label = label.to_lowercase();
                // The letters of the query in order, not necessarily next to each other.
                let mut rest = label.chars();
                query.chars().all(|q| rest.any(|c| c == q))
            })
            .take(9)
            .cloned()
            .collect()
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        self.owner
            .update(cx, |twc, tcx| twc.command(command, window, tcx));
    }
}

impl Render for Palette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.matching(cx);
        v_flex()
            .gap_2()
            .child(Input::new(&self.input))
            .children(rows.into_iter().enumerate().map(|(i, (label, command))| {
                div()
                    .id(("palette", i))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(cx.theme().foreground)
                    .hover(|d| d.bg(cx.theme().list_hover))
                    .child(label)
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.run(command.clone(), window, cx)
                        }),
                    )
            }))
    }
}
