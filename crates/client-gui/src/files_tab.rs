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
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    notification::NotificationType,
    v_flex,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PLACES: [&str; 9] = [
    "/", "/home", "/var/www", "/var/log", "/etc", "/opt", "/srv", "/root", "/tmp",
];
const PAGE: usize = 200;
const MAX_UPLOAD: u64 = 20 * 1024 * 1024;

#[derive(Clone)]
pub struct Browser {
    /// Path, name of a new folder, destination, permissions, owner.
    inputs: [Entity<InputState>; 5],
    /// The listing on screen: it stays while the next one is read.
    shown: Value,
    back: Vec<String>,
    selected: Option<String>,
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
    let dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Downloads");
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

impl Twc {
    fn browser(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Browser {
        if let Some(found) = self.file_views.get(&id) {
            return found.clone();
        }
        let inputs = ["", "fmNewName", "fmTarget", "fmMode", "fmOwnerNew"].map(|hint| {
            let hint = if hint.is_empty() {
                "/".to_owned()
            } else {
                self.tr(hint)
            };
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        });
        let browser = Browser {
            inputs,
            shown: Value::Null,
            back: Vec::new(),
            selected: None,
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
                browser.back.push(here);
            }
            browser.selected = None;
            browser.rows = PAGE;
        }
        self.act(id, "files", json!({ "path": path }), window, cx);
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
                if let Some(job) = jobs.first().filter(|j| j["state"] == "done") {
                    twc.toast(NotificationType::Success, outcome(job), window, cx);
                }
                let here = twc
                    .file_views
                    .get(&id)
                    .map(|b| text(&b.shown, "path"))
                    .unwrap_or_default();
                twc.files_open(id, here, false, window, cx);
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
        path: String,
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
            json!({ "path": path }),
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
        ui::button(SharedString::from(key))
            .xsmall()
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.files_open(id, path.clone(), true, window, cx);
            }))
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
            if path != text(&browser.shown, "path") {
                let value = path.clone();
                browser.inputs[0].update(cx, |input, cx| input.set_value(value, window, cx));
            }
            browser.shown = found;
            self.file_views.insert(id, browser.clone());
        }
        let here = text(&browser.shown, "path");
        let mut out = vec![self.files_toolbar(id, &browser, cx)];
        out.extend(self.status_for(
            cx,
            id,
            &[
                "files",
                "file-view",
                "file-get",
                "file-put",
                "file-mkdir",
                "file-move",
                "file-copy",
                "file-delete",
                "file-mode",
                "file-owner",
            ],
        ));
        if here.is_empty() {
            return out;
        }
        if let Some(card) = self.files_selection(id, &browser, cx) {
            out.push(card);
        }
        if let Some(view) = self.m.result(id, "file-view").cloned()
            && browser.selected.is_some()
            && text(&view, "path") == join(&here, browser.selected.as_deref().unwrap_or_default())
        {
            let mut body = Vec::new();
            if view["binary"] == true {
                body.push(ui::muted(cx, self.tr("fmBinary")).into_any_element());
            } else {
                if view["truncated"] == true {
                    body.push(ui::muted(cx, self.tr("fmCut")).into_any_element());
                }
                // A very long text is cut to what a window can lay out.
                let lines: Vec<String> = text(&view, "text")
                    .lines()
                    .take(400)
                    .map(str::to_owned)
                    .collect();
                body.push(
                    div()
                        .w_full()
                        .p_2()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .text_xs()
                        .font_family(cx.theme().mono_font_family.clone())
                        .children(lines.into_iter().map(|l| {
                            div().min_h(px(16.)).child(if l.is_empty() {
                                " ".to_owned()
                            } else {
                                l
                            })
                        }))
                        .into_any_element(),
                );
            }
            out.push(ui::card(cx, Some(text(&view, "path")), body).into_any_element());
        }
        out.push(self.files_table(id, &browser, cx));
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
                ui::button(SharedString::from(format!("fm-back-{id}")))
                    .xsmall()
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
                    .child(Input::new(&path_input)),
            )
            .child(
                ui::button(SharedString::from(format!("fm-go-{id}")))
                    .xsmall()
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
        let mut actions = ui::row().child(hidden);
        if writable {
            actions = actions
                .child(div().w(px(220.)).child(Input::new(&name_input)))
                .child(
                    ui::button(SharedString::from(format!("fm-mkdir-{id}")))
                        .xsmall()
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
                    ui::button(SharedString::from(format!("fm-upload-{id}")))
                        .xsmall()
                        .label(self.tr("fmUpload"))
                        .icon(ui::icon("upload", 14., cx.theme().foreground))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.files_pick(id, window, cx);
                        })),
                )
                .child(ui::muted(cx, self.tr("fmDrop")));
        } else if !here.is_empty() {
            actions = actions.child(ui::muted(cx, self.tr("fmReadOnly")));
        }
        v_flex()
            .w_full()
            .gap_2()
            .child(navigation)
            .child(places)
            .child(actions)
            .into_any_element()
    }

    fn checkbox_hidden(&self, id: u64, on: bool, cx: &mut Context<Self>) -> AnyElement {
        ui::button(SharedString::from(format!("fm-hidden-{id}")))
            .xsmall()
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

    /// What can be done with the chosen entry.
    fn files_selection(
        &mut self,
        id: u64,
        browser: &Browser,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let name = browser.selected.clone()?;
        let here = text(&browser.shown, "path");
        let entry = browser.shown["entries"]
            .as_array()?
            .iter()
            .find(|e| e["name"] == name.as_str())?
            .clone();
        let path = join(&here, &name);
        let folder = entry["folder"] == true;
        let writable = browser.shown["writable"] == true;
        let small = |key: &str, label: String| {
            ui::button(SharedString::from(format!("fm-{key}-{id}")))
                .xsmall()
                .label(label)
        };
        let mut first = ui::row();
        if folder {
            first = first.child(self.go_button(
                id,
                format!("fm-open-{id}"),
                self.tr("fmOpen"),
                path.clone(),
                cx,
            ));
        } else {
            let view = path.clone();
            let get = path.clone();
            first = first
                .child(small("view", self.tr("fmView")).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.act(id, "file-view", json!({ "path": view }), window, cx);
                    },
                )))
                .child(
                    small("get", self.tr("fmDownload"))
                        .icon(ui::icon("download", 14., cx.theme().foreground))
                        .disabled(self.m.is_busy(id, "file-get"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.files_download(id, get.clone(), window, cx);
                        })),
                );
        }
        let mut body = Vec::new();
        // Copying only reads the original, so it is offered for system files too.
        let target_input = browser.inputs[2].clone();
        let (from, base) = (path.clone(), here.clone());
        let ask_transfer = |action: &'static str, word: &'static str, key: &'static str| {
            let (target_input, from, base) = (target_input.clone(), from.clone(), base.clone());
            move |this: &mut Twc, _: &ClickEvent, window: &mut Window, cx: &mut Context<Twc>| {
                let to = target_input.read(cx).value().trim().to_owned();
                if to.is_empty() {
                    return;
                }
                // A bare name means this folder.
                let to = if to.starts_with('/') {
                    to
                } else {
                    join(&base, &to)
                };
                let question = this.trf(key, &[("from", from.clone()), ("to", to.clone())]);
                this.files_change(
                    id,
                    action,
                    word,
                    json!({ "path": from, "to": to }),
                    question,
                    window,
                    cx,
                );
            }
        };
        let mut transfer = ui::row().child(div().w(px(320.)).child(Input::new(&browser.inputs[2])));
        if writable {
            transfer = transfer.child(
                small("move", self.tr("fmRename")).on_click(cx.listener(ask_transfer(
                    "file-move",
                    "MOVE",
                    "fmAskMove",
                ))),
            );
        }
        transfer = transfer.child(
            small("copy", self.tr("fmCopy")).on_click(cx.listener(ask_transfer(
                "file-copy",
                "COPY",
                "fmAskCopy",
            ))),
        );
        if writable {
            let delete = path.clone();
            first = first.child(small("delete", self.tr("fmDelete")).danger().on_click(
                cx.listener(move |this, _, window, cx| {
                    let question = this.trf("fmAskDelete", &[("path", delete.clone())]);
                    this.files_change(
                        id,
                        "file-delete",
                        "DELETE",
                        json!({ "path": delete }),
                        question,
                        window,
                        cx,
                    );
                }),
            ));
        }
        body.push(first.into_any_element());
        body.push(transfer.into_any_element());
        if writable && entry["kind"] != "link" {
            let mode_input = browser.inputs[3].clone();
            let owner_input = browser.inputs[4].clone();
            let (for_mode, for_owner) = (path.clone(), path.clone());
            body.push(
                ui::row()
                    .child(div().w(px(200.)).child(Input::new(&browser.inputs[3])))
                    .child(small("mode", self.tr("fmChange")).on_click(cx.listener(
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
                    .child(div().w(px(260.)).child(Input::new(&browser.inputs[4])))
                    .child(small("owner", self.tr("fmChange")).on_click(cx.listener(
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
        Some(ui::card(cx, Some(path), body).into_any_element())
    }

    fn files_table(&mut self, id: u64, browser: &Browser, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (key, reverse) = browser.sort;
        let mut entries: Vec<&Value> = browser.shown["entries"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|e| browser.hidden || !text(e, "name").starts_with('.'))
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
        let header = h_flex()
            .w_full()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .font_semibold()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(head(0, self.tr("fmName"), cx)),
            )
            .child(div().w(px(90.)).child(head(1, self.tr("fmSize"), cx)))
            .child(div().w(px(140.)).child(head(2, self.tr("fmChanged"), cx)))
            .child(div().w(px(140.)).child(self.tr("fmOwner")))
            .child(div().w(px(90.)).child(self.tr("fmRights")));
        let rows = entries.into_iter().take(browser.rows).map(|e| {
            let name = text(e, "name");
            let folder = e["folder"] == true;
            let link = e["kind"] == "link";
            let chosen = browser.selected.as_deref() == Some(name.as_str());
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
            let click = name.clone();
            h_flex()
                .id(SharedString::from(format!("fm-row-{id}-{name}")))
                .w_full()
                .gap_2()
                .px_2()
                .py_1()
                .text_sm()
                .cursor_pointer()
                .rounded_sm()
                .when(chosen, |r| r.bg(theme.accent))
                .hover(|r| r.bg(theme.accent))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(ui::icon(icon, 15., color))
                        .child(div().min_w_0().truncate().child(name)),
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
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let Some(b) = this.file_views.get_mut(&id) else {
                        return;
                    };
                    b.selected = Some(click.clone());
                    let path = join(&text(&b.shown, "path"), &click);
                    if event.click_count() > 1 {
                        if folder {
                            this.files_open(id, path, true, window, cx);
                        } else {
                            this.act(id, "file-view", json!({ "path": path }), window, cx);
                        }
                    }
                    cx.notify();
                }))
                .into_any_element()
        });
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
                        Button::new("fm-more")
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
        let writable = browser.shown["writable"] == true;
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
