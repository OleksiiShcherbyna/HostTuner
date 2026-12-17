//! The file browser of a server.
use crate::{
    Cont, Twc,
    dialogs::{Block, Done},
    outcome, ui,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, ExternalPaths,
    InteractiveElement as _, IntoElement, ParentElement, PathPromptOptions, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Editor, EditorState, Input, InputEvent, InputState},
    notification::NotificationType,
    v_flex,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

const PLACES: [&str; 9] = [
    "/", "/home", "/var/www", "/var/log", "/etc", "/opt", "/srv", "/root", "/tmp",
];
const PAGE: usize = 200;
const MAX_UPLOAD: u64 = 20 * 1024 * 1024;
/// Width of the column with the buttons of a row.
const ACTIONS: f32 = 150.;

/// What takes the place of the list.
#[derive(Clone, PartialEq)]
pub enum Panel {
    List,
    /// One file or folder: contents, name, permissions, owner.
    Edit(String),
    /// Where to copy or move these.
    Transfer(Vec<String>, bool),
}

#[derive(Clone)]
pub struct Browser {
    /// Path, name of something new, destination, permissions, owner, filter, new name.
    inputs: [Entity<InputState>; 7],
    /// The open file and its editor: each file gets its own, for its language.
    editor: Option<(String, Entity<EditorState>)>,
    /// The listing on screen: it stays while the next one is read.
    shown: Value,
    /// Folders already seen: they open at once and are read again behind.
    cache: HashMap<String, Value>,
    wanted: String,
    back: Vec<String>,
    checked: BTreeSet<String>,
    panel: Panel,
    /// 0 name, 1 size, 2 changed; `true` turns the order round.
    sort: (u8, bool),
    hidden: bool,
    rows: usize,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

fn parent(path: &str) -> String {
    Path::new(path)
        .parent()
        .map_or_else(|| "/".to_owned(), |p| p.to_string_lossy().into_owned())
}

fn size_text(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// A name in the Downloads folder that no file has yet.
fn download_path(name: &str) -> PathBuf {
    let dir = tw_client::ssh::home().join("Downloads");
    // The name comes from the server: only its last part is used.
    let name = Path::new(name)
        .file_name()
        .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
    let mut path = dir.join(&name);
    let mut copy = 1;
    while path.exists() {
        path = dir.join(format!("{copy}-{name}"));
        copy += 1;
    }
    path
}

/// `rwxr-x---` as `750`.
fn octal(mode: &str) -> String {
    mode.as_bytes()
        .chunks(3)
        .map(|c| {
            let bits = c.iter().enumerate().fold(0u8, |n, (i, letter)| {
                if matches!(letter, b'-' | b'S' | b'T') {
                    n
                } else {
                    n | (4 >> i)
                }
            });
            char::from(b'0' + bits)
        })
        .collect()
}

/// The grammar for a file, by its name and, for scripts without an ending, its first line.
fn language(name: &str, content: &str) -> &'static str {
    let name = name.to_lowercase();
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    match ending {
        "sh" | "bash" | "zsh" | "env" | "bashrc" | "profile" => "bash",
        "json" => "json",
        "yml" | "yaml" => "yaml",
        "toml" | "ini" | "conf" | "cfg" | "cnf" | "service" | "timer" | "socket" | "list" => "toml",
        "py" => "python",
        "rs" => "rust",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" => "typescript",
        "tsx" | "jsx" => "tsx",
        "html" | "htm" | "xml" | "vue" => "html",
        "css" => "css",
        "md" => "markdown",
        "sql" => "sql",
        "php" => "php",
        "go" => "go",
        "c" | "h" => "c",
        "diff" | "patch" => "diff",
        _ if name == "makefile" => "make",
        _ if name.starts_with(".env") => "bash",
        _ => match content.lines().next() {
            Some(first) if first.starts_with("#!") && first.contains("python") => "python",
            Some(first) if first.starts_with("#!") => "bash",
            _ => "text",
        },
    }
}

fn entry(shown: &Value, name: &str) -> Option<Value> {
    shown["entries"]
        .as_array()?
        .iter()
        .find(|e| e["name"] == name)
        .cloned()
}

fn icon_button(key: String, icon: &str, tip: String, color: gpui::Hsla) -> Button {
    crate::ui::pill(SharedString::from(key))
        .cursor_pointer()
        .xsmall()
        .ghost()
        .icon(ui::icon(icon, 14., color))
        .tooltip(tip)
}

impl Twc {
    fn browser(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Browser {
        if let Some(found) = self.file_views.get(&id) {
            return found.clone();
        }
        let inputs = [
            "",
            "fmNewName",
            "fmTarget",
            "fmMode",
            "fmOwnerNew",
            "fmFilter",
            "fmNewNameShort",
        ]
        .map(|hint| {
            let hint = if hint.is_empty() {
                "/".to_owned()
            } else {
                self.tr(hint)
            };
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        });
        // The list follows the filter as it is typed, and Enter in the path goes there.
        cx.subscribe(&inputs[5], |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(
            &inputs[0],
            window,
            move |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let path = input.read(cx).value().trim().to_owned();
                    this.files_open(id, path, true, window, cx);
                }
            },
        )
        .detach();
        let browser = Browser {
            inputs,
            editor: None,
            shown: Value::Null,
            cache: HashMap::new(),
            wanted: String::new(),
            back: Vec::new(),
            checked: BTreeSet::new(),
            panel: Panel::List,
            sort: (0, false),
            hidden: false,
            rows: PAGE,
        };
        self.file_views.insert(id, browser.clone());
        browser
    }

    fn files_open(
        &mut self,
        id: u64,
        path: String,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(browser) = self.file_views.get_mut(&id) {
            let here = text(&browser.shown, "path");
            if remember && !here.is_empty() && here != path {
                browser.back.push(here.clone());
            }
            if here != path {
                browser.checked.clear();
                browser.rows = PAGE;
                browser.inputs[5].update(cx, |i, cx| i.set_value("", window, cx));
            }
            browser.panel = Panel::List;
            browser.wanted = path.clone();
            if let Some(seen) = browser.cache.get(&path) {
                browser.shown = seen.clone();
                browser.inputs[0].update(cx, |i, cx| i.set_value(path.clone(), window, cx));
            }
        }
        self.act(id, "files", json!({ "path": path }), window, cx);
        cx.notify();
    }

    /// Asks for the typed word, does the change and reads the folder again.
    #[allow(clippy::too_many_arguments)]
    fn files_change(
        &mut self,
        id: u64,
        action: &'static str,
        word: &'static str,
        params: Value,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done: Done = Box::new(move |twc, words, window, cx| {
            let then: Cont = Box::new(move |twc, jobs, window, cx| {
                let ok = jobs.first().filter(|j| j["state"] == "done");
                if let Some(job) = ok {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                let Some(browser) = twc.file_views.get_mut(&id) else {
                    return;
                };
                let here = text(&browser.shown, "path");
                browser.cache.clear();
                // A saved file stays open; anything else goes back to the list.
                let stay = action == "file-save" || ok.is_none();
                let panel = browser.panel.clone();
                if !stay {
                    browser.checked.clear();
                }
                twc.files_open(id, here, false, window, cx);
                if stay && let Some(browser) = twc.file_views.get_mut(&id) {
                    browser.panel = panel;
                }
            });
            twc.run(action, &[id], params, &words, window, cx, Some(then));
        });
        let danger = matches!(action, "file-delete" | "file-move");
        self.consent(
            &[word],
            vec![Block::Pre(question)],
            &[id],
            danger,
            done,
            window,
            cx,
        );
    }

    fn files_download(
        &mut self,
        id: u64,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then: Cont = Box::new(move |twc, jobs, window, cx| {
            let Some(result) = jobs
                .first()
                .filter(|j| j["state"] == "done")
                .map(|j| &j["result"])
            else {
                return;
            };
            let target = download_path(&text(result, "name"));
            let written = STANDARD
                .decode(text(result, "data"))
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    use std::io::Write as _;
                    std::fs::create_dir_all(target.parent().unwrap_or(Path::new(".")))
                        .and_then(|()| std::fs::File::create_new(&target))
                        .and_then(|mut f| f.write_all(&bytes))
                        .map_err(|e| e.to_string())
                });
            match written {
                Ok(()) => {
                    let done = twc.trf("fmSaved", &[("path", target.display().to_string())]);
                    twc.toast(NotificationType::Success, done, window, cx);
                }
                Err(e) => twc.error(format!("{}: {e}", target.display()), window, cx),
            }
        });
        self.run(
            "file-get",
            &[id],
            json!({ "paths": paths }),
            &[],
            window,
            cx,
            Some(then),
        );
    }

    fn files_upload(&mut self, id: u64, local: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.file_views.get(&id).map(|b| text(&b.shown, "path")) else {
            return;
        };
        let Some(name) = local.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        let content = match std::fs::metadata(local) {
            Ok(m) if !m.is_file() => Err(self.tr("fmNotFile")),
            Ok(m) if m.len() > MAX_UPLOAD => Err(self.tr("fmTooBig")),
            Ok(_) => std::fs::read(local).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match content {
            Ok(bytes) => {
                let path = join(&folder, &name);
                let question = self.trf("fmAskUpload", &[("name", name), ("path", folder)]);
                self.files_change(
                    id,
                    "file-put",
                    "UPLOAD",
                    json!({ "path": path, "data": STANDARD.encode(bytes) }),
                    question,
                    window,
                    cx,
                );
            }
            Err(e) => self.error(format!("{}: {e}", local.display()), window, cx),
        }
    }

    fn files_pick(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = picked.await else { return };
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.first() {
                        this.files_upload(id, path, window, cx);
                    }
                }
                Ok(None) => {}
                Err(e) => this.error(e.to_string(), window, cx),
            });
        })
        .detach();
    }

    fn go_button(
        &self,
        id: u64,
        key: String,
        label: String,
        path: String,
        cx: &mut Context<Self>,
    ) -> Button {
        crate::ui::pill(SharedString::from(key))
            .cursor_pointer()
            .xsmall()
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.files_open(id, path.clone(), true, window, cx);
            }))
    }

    fn files_delete(
        &mut self,
        id: u64,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = match paths.as_slice() {
            [one] => one.clone(),
            many => format!("\n{}", many.join("\n")),
        };
        let question = self.trf("fmAskDelete", &[("path", what)]);
        self.files_change(
            id,
            "file-delete",
            "DELETE",
            json!({ "paths": paths }),
            question,
            window,
            cx,
        );
    }

    /// Opens one entry: a folder is entered, a file is shown with what can be done with it.
    fn files_edit(&mut self, id: u64, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.file_views.get_mut(&id) else {
            return;
        };
        let Some(found) = entry(&browser.shown, &name) else {
            return;
        };
        let path = join(&text(&browser.shown, "path"), &name);
        let values = [
            (3, octal(&text(&found, "mode"))),
            (
                4,
                format!("{}:{}", text(&found, "owner"), text(&found, "group")),
            ),
            (6, name.clone()),
        ];
        for (at, value) in values {
            browser.inputs[at].update(cx, |i, cx| i.set_value(value, window, cx));
        }
        browser.panel = Panel::Edit(name);
        browser.editor = None;
        if found["folder"] != true {
            self.act(id, "file-view", json!({ "path": path }), window, cx);
        }
        cx.notify();
    }

    fn files_transfer(
        &mut self,
        id: u64,
        names: Vec<String>,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = self.file_views.get_mut(&id) else {
            return;
        };
        let here = text(&browser.shown, "path");
        let start = match names.as_slice() {
            [one] => join(&here, one),
            _ => join(&here, ""),
        };
        browser.inputs[2].update(cx, |i, cx| i.set_value(start, window, cx));
        browser.panel = Panel::Transfer(names, copy);
        cx.notify();
    }

    pub fn files_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut browser = self.browser(id, window, cx);
        if let Some(found) = self.m.result(id, "files").cloned()
            && found != browser.shown
        {
            let path = text(&found, "path");
            // An answer for a folder already left does not replace the one on screen.
            if path == browser.wanted || !browser.cache.contains_key(&browser.wanted) {
                if path != text(&browser.shown, "path") {
                    let value = path.clone();
                    browser.inputs[0].update(cx, |i, cx| i.set_value(value, window, cx));
                }
                browser.cache.insert(path, found.clone());
                if !browser.wanted.is_empty() {
                    browser.cache.insert(browser.wanted.clone(), found.clone());
                }
                browser.shown = found;
                self.file_views.insert(id, browser.clone());
            }
        }
        // The text of the file being looked at goes into an editor once.
        if let Panel::Edit(name) = &browser.panel {
            let path = join(&text(&browser.shown, "path"), name);
            if browser.editor.as_ref().is_none_or(|(of, _)| *of != path)
                && let Some(view) = self.m.result(id, "file-view")
                && view["path"] == path.as_str()
                && view["binary"] != true
            {
                let content = text(view, "text");
                let language = language(name, &content);
                let editor = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(language)
                        .line_number(true)
                        .searchable(true)
                });
                editor.update(cx, |e, cx| e.set_value(content, window, cx));
                browser.editor = Some((path, editor));
                self.file_views.insert(id, browser.clone());
            }
        }
        let mut out = vec![self.files_toolbar(id, &browser, cx)];
        // Only failures take room of their own: nothing on screen moves while work runs.
        for action in [
            "files",
            "file-view",
            "file-get",
            "file-put",
            "file-save",
            "file-mkdir",
            "file-move",
            "file-copy",
            "file-delete",
            "file-mode",
            "file-owner",
        ] {
            out.extend(self.failure(cx, id, action));
        }
        if browser.shown.is_null() {
            out.push(ui::muted(cx, self.tr("fmReading")).into_any_element());
            return out;
        }
        match browser.panel.clone() {
            Panel::List => {
                out.push(self.files_selected(id, &browser, cx));
                out.push(self.files_table(id, &browser, cx));
            }
            Panel::Edit(name) => out.push(self.files_editor(id, &browser, &name, cx)),
            Panel::Transfer(names, copy) => {
                out.push(self.files_destination(id, &browser, names, copy, cx))
            }
        }
        out
    }

    fn files_toolbar(&mut self, id: u64, browser: &Browser, cx: &mut Context<Self>) -> AnyElement {
        let here = text(&browser.shown, "path");
        let writable = browser.shown["writable"] == true;
        let path_input = browser.inputs[0].clone();
        let name_input = browser.inputs[1].clone();
        let back = browser.back.last().cloned();
        let navigation = ui::row()
            .w_full()
            .child(
                crate::ui::pill(SharedString::from(format!("fm-back-{id}")))
                    .cursor_pointer()
                    .small()
                    .icon(ui::icon("arrow-left", 14., cx.theme().foreground))
                    .tooltip(self.tr("fmBack"))
                    .disabled(back.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let previous = this.file_views.get_mut(&id).and_then(|b| b.back.pop());
                        if let Some(previous) = previous {
                            this.files_open(id, previous, false, window, cx);
                        }
                    })),
            )
            .child(
                self.go_button(
                    id,
                    format!("fm-up-{id}"),
                    self.tr("fmUp"),
                    parent(&here),
                    cx,
                )
                .icon(ui::icon("arrow-up", 14., cx.theme().foreground))
                .disabled(here == "/" || here.is_empty()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(Input::new(&path_input).small()),
            )
            .child(
                crate::ui::pill(SharedString::from(format!("fm-go-{id}")))
                    .cursor_pointer()
                    .small()
                    .label(self.tr("fmGo"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let path = path_input.read(cx).value().trim().to_owned();
                        this.files_open(id, path, true, window, cx);
                    })),
            )
            .child(
                self.go_button(
                    id,
                    format!("fm-again-{id}"),
                    String::new(),
                    if here.is_empty() {
                        "/".to_owned()
                    } else {
                        here.clone()
                    },
                    cx,
                )
                .icon(ui::icon("refresh-cw", 14., cx.theme().foreground)),
            );
        let places = ui::row().children(PLACES.iter().map(|place| {
            self.go_button(
                id,
                format!("fm-place-{id}-{place}"),
                (*place).to_owned(),
                (*place).to_owned(),
                cx,
            )
            .when(here == *place, |b| b.primary())
        }));
        let hidden = self.checkbox_hidden(id, browser.hidden, cx);
        let folder = here.clone();
        let filter = browser.inputs[5].clone();
        let busy = [
            "files",
            "file-view",
            "file-get",
            "file-put",
            "file-save",
            "file-move",
            "file-copy",
            "file-delete",
        ]
        .iter()
        .any(|a| self.m.is_busy(id, a));
        let mut actions = ui::row()
            .w_full()
            .child(div().w(px(220.)).child(Input::new(&filter).small()))
            .child(hidden)
            .child(div().flex_1());
        if writable {
            let (new_file, in_folder) = (name_input.clone(), folder.clone());
            actions = actions
                .child(div().w(px(200.)).child(Input::new(&name_input).small()))
                .child(
                    crate::ui::pill(SharedString::from(format!("fm-newfile-{id}")))
                        .cursor_pointer()
                        .small()
                        .label(self.tr("fmNewFile"))
                        .icon(ui::icon("file-plus", 14., cx.theme().foreground))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let name = new_file.read(cx).value().trim().to_owned();
                            if name.is_empty() || name.contains('/') {
                                return;
                            }
                            let path = join(&in_folder, &name);
                            let question = this.trf("fmAskFile", &[("path", path.clone())]);
                            this.files_change(
                                id,
                                "file-put",
                                "UPLOAD",
                                json!({ "path": path, "data": "" }),
                                question,
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    crate::ui::pill(SharedString::from(format!("fm-mkdir-{id}")))
                        .cursor_pointer()
                        .small()
                        .label(self.tr("fmNewFolder"))
                        .icon(ui::icon("folder-plus", 14., cx.theme().foreground))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let name = name_input.read(cx).value().trim().to_owned();
                            if name.is_empty() || name.contains('/') {
                                return;
                            }
                            let path = join(&folder, &name);
                            let question = this.trf("fmAskFolder", &[("path", path.clone())]);
                            this.files_change(
                                id,
                                "file-mkdir",
                                "CREATE",
                                json!({ "path": path }),
                                question,
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    crate::ui::pill(SharedString::from(format!("fm-upload-{id}")))
                        .cursor_pointer()
                        .small()
                        .label(self.tr("fmUpload"))
                        .icon(ui::icon("upload", 14., cx.theme().foreground))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.files_pick(id, window, cx);
                        })),
                );
        } else if !here.is_empty() {
            actions = actions.child(ui::muted(cx, self.tr("fmReadOnly")));
        }
        if busy {
            actions = actions.child(ui::muted(cx, self.tr("fmReading")));
        }
        let mut foot = ui::row().w_full();
        if writable {
            foot = foot.child(ui::muted(cx, self.tr("fmDrop")));
        }
        let body = v_flex()
            .w_full()
            .gap_3()
            .child(navigation)
            .child(places)
            .child(actions)
            .child(foot)
            .into_any_element();
        ui::card(cx, None, vec![body]).into_any_element()
    }

    fn checkbox_hidden(&self, id: u64, on: bool, cx: &mut Context<Self>) -> AnyElement {
        crate::ui::pill(SharedString::from(format!("fm-hidden-{id}")))
            .cursor_pointer()
            .small()
            .label(self.tr("fmHidden"))
            .when(on, |b| b.primary())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(b) = this.file_views.get_mut(&id) {
                    b.hidden = !b.hidden;
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The bar over the list, for everything that is ticked. It is always there, so that
    /// ticking does not move the list.
    fn files_selected(&mut self, id: u64, browser: &Browser, cx: &mut Context<Self>) -> AnyElement {
        let here = text(&browser.shown, "path");
        let names: Vec<String> = browser.checked.iter().cloned().collect();
        let paths: Vec<String> = names.iter().map(|n| join(&here, n)).collect();
        let none = names.is_empty();
        let writable = browser.shown["writable"] == true;
        let button = |key: &str, label: String, icon: &str, cx: &mut Context<Self>| {
            crate::ui::pill(SharedString::from(format!("fm-all-{key}-{id}")))
                .cursor_pointer()
                .small()
                .label(label)
                .icon(ui::icon(icon, 14., cx.theme().foreground))
                .disabled(none)
        };
        let get = paths.clone();
        let (copy_names, move_names) = (names.clone(), names.clone());
        let delete = paths.clone();
        let bar = ui::row()
            .w_full()
            .child(
                div()
                    .w(px(120.))
                    .flex_none()
                    .text_sm()
                    .child(self.trf("fmChosen", &[("n", names.len().to_string())])),
            )
            .child(
                button("get", self.tr("fmDownload"), "download", cx).on_click(cx.listener(
                    move |this, _, window, cx| this.files_download(id, get.clone(), window, cx),
                )),
            )
            .child(
                button("copy", self.tr("fmCopy"), "copy", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.files_transfer(id, copy_names.clone(), true, window, cx)
                    },
                )),
            )
            .child(
                button("move", self.tr("fmMove"), "folder-input", cx)
                    .disabled(none || !writable)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.files_transfer(id, move_names.clone(), false, window, cx)
                    })),
            )
            .child(
                button("delete", self.tr("fmDelete"), "trash", cx)
                    .danger()
                    .disabled(none || !writable)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.files_delete(id, delete.clone(), window, cx)
                    })),
            )
            .into_any_element();
        ui::card(cx, None, vec![bar]).into_any_element()
    }

    /// Where to copy or move: typed, or picked among the folders at hand.
    fn files_destination(
        &mut self,
        id: u64,
        browser: &Browser,
        names: Vec<String>,
        copy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let here = text(&browser.shown, "path");
        let input = browser.inputs[2].clone();
        let folders: Vec<String> = std::iter::once(parent(&here))
            .chain(
                browser.shown["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["folder"] == true && !names.contains(&text(e, "name")))
                    .map(|e| join(&here, &text(e, "name"))),
            )
            .chain(PLACES.iter().map(|p| (*p).to_owned()))
            .take(24)
            .collect();
        let chips = ui::row().children(folders.into_iter().enumerate().map(|(at, folder)| {
            let input = browser.inputs[2].clone();
            crate::ui::pill(SharedString::from(format!("fm-to-{id}-{at}")))
                .cursor_pointer()
                .small()
                .ghost()
                .label(folder.clone())
                .on_click(cx.listener(move |_, _, window, cx| {
                    let folder = folder.clone();
                    input.update(cx, |i, cx| i.set_value(folder, window, cx));
                }))
        }));
        let paths: Vec<String> = names.iter().map(|n| join(&here, n)).collect();
        let base = here.clone();
        let (action, word, ask) = if copy {
            ("file-copy", "COPY", "fmAskCopy")
        } else {
            ("file-move", "MOVE", "fmAskMove")
        };
        let what = names.join(", ");
        let title = format!(
            "{}: {what}",
            self.tr(if copy { "fmCopy" } else { "fmMove" })
        );
        let buttons = ui::row()
            .child(
                crate::ui::pill(SharedString::from(format!("fm-ok-{id}")))
                    .cursor_pointer()
                    .small()
                    .primary()
                    .label(self.tr(if copy { "fmCopy" } else { "fmMove" }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let to = input.read(cx).value().trim().to_owned();
                        if to.is_empty() {
                            return;
                        }
                        // A bare name means this folder.
                        let to = if to.starts_with('/') {
                            to
                        } else {
                            join(&base, &to)
                        };
                        let question =
                            this.trf(ask, &[("from", paths.join("\n")), ("to", to.clone())]);
                        this.files_change(
                            id,
                            action,
                            word,
                            json!({ "paths": paths, "to": to }),
                            question,
                            window,
                            cx,
                        );
                    })),
            )
            .child(self.close_button(id, self.tr("fmCancel"), cx));
        let body = vec![
            ui::muted(cx, self.tr("fmTo")).into_any_element(),
            div()
                .w_full()
                .child(Input::new(&browser.inputs[2]).small())
                .into_any_element(),
            chips.into_any_element(),
            buttons.into_any_element(),
        ];
        ui::card(cx, Some(title), body).into_any_element()
    }

    fn close_button(&self, id: u64, label: String, cx: &mut Context<Self>) -> Button {
        crate::ui::pill(SharedString::from(format!("fm-close-{id}")))
            .cursor_pointer()
            .small()
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(b) = this.file_views.get_mut(&id) {
                    b.panel = Panel::List;
                }
                cx.notify();
            }))
    }

    /// One file or folder: its text, name, permissions and owner.
    fn files_editor(
        &mut self,
        id: u64,
        browser: &Browser,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let here = text(&browser.shown, "path");
        let path = join(&here, name);
        let Some(found) = entry(&browser.shown, name) else {
            return ui::row()
                .child(self.close_button(id, self.tr("fmClose"), cx))
                .into_any_element();
        };
        let writable = browser.shown["writable"] == true;
        let folder = found["folder"] == true;
        let view = self
            .m
            .result(id, "file-view")
            .filter(|v| v["path"] == path.as_str())
            .cloned();
        let editable = view.as_ref().is_some_and(|v| v["editable"] == true);
        let get = path.clone();
        let mut top = ui::row()
            .child(self.close_button(id, self.tr("fmClose"), cx))
            .child(
                crate::ui::pill(SharedString::from(format!("fm-get-{id}")))
                    .cursor_pointer()
                    .small()
                    .label(self.tr("fmDownload"))
                    .icon(ui::icon("download", 14., cx.theme().foreground))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.files_download(id, vec![get.clone()], window, cx)
                    })),
            );
        let opened = browser
            .editor
            .as_ref()
            .filter(|(of, _)| *of == path)
            .map(|(_, editor)| editor.clone());
        if editable && let Some(editor) = opened.clone() {
            let target = path.clone();
            top = top.child(
                crate::ui::pill(SharedString::from(format!("fm-save-{id}")))
                    .cursor_pointer()
                    .small()
                    .primary()
                    .label(self.tr("fmSave"))
                    .icon(ui::icon("save", 14., cx.theme().primary_foreground))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let content = editor.read(cx).value().to_string();
                        let question = this.trf("fmAskSave", &[("path", target.clone())]);
                        this.files_change(
                            id,
                            "file-save",
                            "SAVE",
                            json!({ "path": target, "data": STANDARD.encode(content) }),
                            question,
                            window,
                            cx,
                        );
                    })),
            );
        }
        let mut body = vec![top.into_any_element()];
        if writable && found["kind"] != "link" {
            let change = |key: &str, label: String| {
                crate::ui::pill(SharedString::from(format!("fm-{key}-{id}")))
                    .cursor_pointer()
                    .small()
                    .label(label)
            };
            let (rename_input, mode_input, owner_input) = (
                browser.inputs[6].clone(),
                browser.inputs[3].clone(),
                browser.inputs[4].clone(),
            );
            let (from, base) = (path.clone(), here.clone());
            let (for_mode, for_owner) = (path.clone(), path.clone());
            body.push(
                ui::row()
                    .child(
                        div()
                            .w(px(220.))
                            .child(Input::new(&browser.inputs[6]).small()),
                    )
                    .child(
                        change("rename", self.tr("fmRenameOnly")).on_click(cx.listener(
                            move |this, _, window, cx| {
                                let new = rename_input.read(cx).value().trim().to_owned();
                                if new.is_empty() || new.contains('/') {
                                    return;
                                }
                                let to = join(&base, &new);
                                let question = this.trf(
                                    "fmAskMove",
                                    &[("from", from.clone()), ("to", to.clone())],
                                );
                                this.files_change(
                                    id,
                                    "file-move",
                                    "MOVE",
                                    json!({ "paths": [from], "to": to }),
                                    question,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .child(Input::new(&browser.inputs[3]).small()),
                    )
                    .child(change("mode", self.tr("fmSetMode")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let mode = mode_input.read(cx).value().trim().to_owned();
                            if mode.is_empty() {
                                return;
                            }
                            let question = this.trf(
                                "fmAskMode",
                                &[("path", for_mode.clone()), ("mode", mode.clone())],
                            );
                            this.files_change(
                                id,
                                "file-mode",
                                "CHANGE",
                                json!({ "path": for_mode, "mode": mode }),
                                question,
                                window,
                                cx,
                            );
                        },
                    )))
                    .child(
                        div()
                            .w(px(200.))
                            .child(Input::new(&browser.inputs[4]).small()),
                    )
                    .child(change("owner", self.tr("fmSetOwner")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let owner = owner_input.read(cx).value().trim().to_owned();
                            if owner.is_empty() {
                                return;
                            }
                            let question = this.trf(
                                "fmAskOwner",
                                &[("path", for_owner.clone()), ("owner", owner.clone())],
                            );
                            this.files_change(
                                id,
                                "file-owner",
                                "CHANGE",
                                json!({ "path": for_owner, "owner": owner }),
                                question,
                                window,
                                cx,
                            );
                        },
                    )))
                    .into_any_element(),
            );
        }
        if !folder {
            match view {
                Some(v) if v["binary"] == true => {
                    body.push(ui::muted(cx, self.tr("fmBinary")).into_any_element())
                }
                Some(v) if opened.is_some() => {
                    if v["truncated"] == true {
                        body.push(ui::muted(cx, self.tr("fmCut")).into_any_element());
                    } else if !editable {
                        body.push(ui::muted(cx, self.tr("fmReadOnly")).into_any_element());
                    }
                    if let Some(editor) = &opened {
                        body.push(
                            Editor::new(editor)
                                .readonly(!editable)
                                .h(px(460.))
                                .into_any_element(),
                        );
                    }
                }
                _ => body.push(ui::muted(cx, self.tr("fmReading")).into_any_element()),
            }
        }
        ui::card(cx, Some(path), body).into_any_element()
    }

    fn files_table(&mut self, id: u64, browser: &Browser, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (key, reverse) = browser.sort;
        let needle = browser.inputs[5].read(cx).value().trim().to_lowercase();
        let writable = browser.shown["writable"] == true;
        let here = text(&browser.shown, "path");
        let mut entries: Vec<&Value> = browser.shown["entries"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|e| browser.hidden || !text(e, "name").starts_with('.'))
                    .filter(|e| text(e, "name").to_lowercase().contains(&needle))
                    .collect()
            })
            .unwrap_or_default();
        // Folders stay on top whatever the order.
        entries.sort_by(|a, b| {
            let order = match key {
                1 => a["size"].as_u64().cmp(&b["size"].as_u64()),
                2 => a["modified"].as_i64().cmp(&b["modified"].as_i64()),
                _ => text(a, "name")
                    .to_lowercase()
                    .cmp(&text(b, "name").to_lowercase()),
            };
            let order = if reverse { order.reverse() } else { order };
            (b["folder"] == true)
                .cmp(&(a["folder"] == true))
                .then(order)
        });
        let total = entries.len();
        let head = |column: u8, label: String, cx: &mut Context<Self>| {
            let arrow = match (key == column, reverse) {
                (true, false) => " ↑",
                (true, true) => " ↓",
                _ => "",
            };
            div()
                .id(SharedString::from(format!("fm-sort-{id}-{column}")))
                .cursor_pointer()
                .child(format!("{label}{arrow}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(b) = this.file_views.get_mut(&id) {
                        b.sort = (column, b.sort.0 == column && !b.sort.1);
                    }
                    cx.notify();
                }))
        };
        let all: Vec<String> = entries.iter().map(|e| text(e, "name")).collect();
        let every = !all.is_empty() && all.iter().all(|n| browser.checked.contains(n));
        let header = h_flex()
            .w_full()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(
                Checkbox::new(SharedString::from(format!("fm-tick-all-{id}")))
                    .cursor_pointer()
                    .checked(every)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        if let Some(b) = this.file_views.get_mut(&id) {
                            b.checked = if *on {
                                all.iter().cloned().collect()
                            } else {
                                BTreeSet::new()
                            };
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(head(0, self.tr("fmName"), cx)),
            )
            .child(div().w(px(90.)).child(head(1, self.tr("fmSize"), cx)))
            .child(div().w(px(140.)).child(head(2, self.tr("fmChanged"), cx)))
            .child(div().w(px(140.)).child(self.tr("fmOwner")))
            .child(div().w(px(90.)).child(self.tr("fmRights")))
            .child(div().w(px(ACTIONS)));
        let tips: [String; 5] = [
            self.tr("fmDownload"),
            self.tr("fmEdit"),
            self.tr("fmCopy"),
            self.tr("fmMove"),
            self.tr("fmDelete"),
        ];
        let rows: Vec<AnyElement> = entries
            .into_iter()
            .take(browser.rows)
            .map(|e| {
                let name = text(e, "name");
                let folder = e["folder"] == true;
                let link = e["kind"] == "link";
                let chosen = browser.checked.contains(&name);
                let (icon, color) = if folder {
                    ("folder", gpui::rgb(0xfcd34d).into())
                } else if link {
                    ("link", theme.muted_foreground)
                } else {
                    ("file", theme.muted_foreground)
                };
                let when = e["modified"]
                    .as_i64()
                    .and_then(|t| u64::try_from(t).ok())
                    .map(crate::tabs::stamp)
                    .unwrap_or_default();
                let size = if folder {
                    String::new()
                } else {
                    size_text(e["size"].as_u64().unwrap_or(0))
                };
                let path = join(&here, &name);
                let (tick, open, edit) = (name.clone(), name.clone(), name.clone());
                let (copy, moved) = (name.clone(), name.clone());
                let (get, delete, into) = (path.clone(), path.clone(), path.clone());
                let color_of = theme.muted_foreground;
                let actions = h_flex()
                    .w(px(ACTIONS))
                    .flex_none()
                    .justify_end()
                    .child(
                        icon_button(
                            format!("fm-r-get-{id}-{name}"),
                            "download",
                            tips[0].clone(),
                            color_of,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.files_download(id, vec![get.clone()], window, cx)
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            format!("fm-r-edit-{id}-{name}"),
                            "pencil",
                            tips[1].clone(),
                            color_of,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.files_edit(id, edit.clone(), window, cx)
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            format!("fm-r-copy-{id}-{name}"),
                            "copy",
                            tips[2].clone(),
                            color_of,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.files_transfer(id, vec![copy.clone()], true, window, cx)
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            format!("fm-r-move-{id}-{name}"),
                            "folder-input",
                            tips[3].clone(),
                            color_of,
                        )
                        .disabled(!writable)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.files_transfer(id, vec![moved.clone()], false, window, cx)
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            format!("fm-r-del-{id}-{name}"),
                            "trash",
                            tips[4].clone(),
                            if writable { theme.danger } else { color_of },
                        )
                        .disabled(!writable)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.files_delete(id, vec![delete.clone()], window, cx)
                            },
                        )),
                    );
                h_flex()
                    .id(SharedString::from(format!("fm-row-{id}-{name}")))
                    .cursor_pointer()
                    .w_full()
                    .h(px(30.))
                    .flex_none()
                    .gap_2()
                    .px_2()
                    .items_center()
                    .text_sm()
                    .rounded_sm()
                    .when(chosen, |r| r.bg(theme.accent))
                    .hover(|r| r.bg(theme.accent))
                    .child(
                        Checkbox::new(SharedString::from(format!("fm-tick-{id}-{name}")))
                            .cursor_pointer()
                            .checked(chosen)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                if let Some(b) = this.file_views.get_mut(&id) {
                                    if *on {
                                        b.checked.insert(tick.clone());
                                    } else {
                                        b.checked.remove(&tick);
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("fm-name-{id}-{name}")))
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .child(ui::icon(icon, 15., color))
                            .child(div().min_w_0().truncate().child(name))
                            // One click: into a folder, or open a file.
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if folder {
                                    this.files_open(id, into.clone(), true, window, cx);
                                } else {
                                    this.files_edit(id, open.clone(), window, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .text_color(theme.muted_foreground)
                            .child(size),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .text_color(theme.muted_foreground)
                            .child(when),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(format!("{}:{}", text(e, "owner"), text(e, "group"))),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(text(e, "mode")),
                    )
                    .child(actions)
                    .into_any_element()
            })
            .collect();
        let mut body = vec![header.into_any_element()];
        body.extend(rows);
        if total == 0 {
            body.push(ui::muted(cx, self.tr("fmEmpty")).into_any_element());
        }
        let left = total.saturating_sub(browser.rows)
            + browser.shown["more"].as_u64().unwrap_or(0) as usize;
        if left > 0 {
            body.push(
                ui::row()
                    .child(ui::muted(
                        cx,
                        self.trf("fmLeft", &[("n", left.to_string())]),
                    ))
                    .child(
                        crate::ui::pill("fm-more")
                            .cursor_pointer()
                            .xsmall()
                            .label(self.tr("fmMore"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(b) = this.file_views.get_mut(&id) {
                                    b.rows += PAGE;
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        div()
            .id(SharedString::from(format!("fm-table-{id}")))
            .w_full()
            .on_drop(
                cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
                    if writable && let Some(path) = dropped.paths().first() {
                        this.files_upload(id, path, window, cx);
                    }
                }),
            )
            .child(ui::card(cx, None, body))
            .into_any_element()
    }
}
