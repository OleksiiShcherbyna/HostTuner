//! The buttons of a Compose project in the containers tab, and the editor of its file.
use crate::{Twc, ui};
use gpui::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, px,
};
use gpui_component::{
    button::ButtonVariants as _,
    input::{Editor, EditorState},
};
use serde_json::json;

impl Twc {
    /// Restart, update, edit and go back, under the title of a project.
    pub(crate) fn compose_buttons(
        &mut self,
        id: u64,
        project: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = ui::row().px_2().flex_wrap();
        for (action, word, label, ask) in [
            ("compose-restart", "RESTART", "cmRestart", "cmAskRestart"),
            ("compose-update", "UPDATE", "cmUpdate", "cmAskUpdate"),
        ] {
            let question = self.trf(ask, &[("name", project.to_owned())]);
            row = row.child(self.ask_button(
                format!("{action}-{id}-{project}"),
                self.tr(label),
                id,
                action,
                word,
                json!({"name": project}),
                question,
                "docker",
                cx,
            ));
        }
        let name = project.to_owned();
        row = row.child(
            ui::button(SharedString::from(format!("cm-edit-{id}-{project}")))
                .label(self.tr("cmEdit"))
                .loading(self.m.is_busy(id, "compose-show"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.compose_edit.insert(id, (name.clone(), None));
                    this.m.jobs.remove(&(id, "compose-show".to_owned()));
                    this.act(id, "compose-show", json!({"name": name}), window, cx);
                })),
        );
        let question = self.trf("cmAskBack", &[("name", project.to_owned())]);
        row.child(self.ask_button(
            format!("compose-back-{id}-{project}"),
            self.tr("cmBack"),
            id,
            "compose-back",
            "BACK",
            json!({"name": project}),
            question,
            "docker",
            cx,
        ))
        .into_any_element()
    }

    /// The file being edited, above the list of containers.
    pub(crate) fn compose_editor(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (project, editor) = self.compose_edit.get(&id).cloned()?;
        let editor = match editor {
            Some(editor) => editor,
            None => {
                let Some(shown) = self.m.result(id, "compose-show") else {
                    let text = self.tr("fmReading");
                    return Some(ui::muted(cx, text).into_any_element());
                };
                let content = shown["text"].as_str().unwrap_or_default().to_owned();
                let editor = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language("yaml")
                        .line_number(true)
                        .searchable(true)
                });
                editor.update(cx, |e, cx| e.set_value(content, window, cx));
                self.compose_edit
                    .insert(id, (project.clone(), Some(editor.clone())));
                editor
            }
        };
        let (saved, name) = (editor.clone(), project.clone());
        let save = ui::button(SharedString::from(format!("cm-save-{id}")))
            .outline()
            .label(self.tr("cmSave"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let content = saved.read(cx).value().to_string();
                let question = this.trf("cmAskSave", &[("name", name.clone())]);
                this.confirmed(
                    id,
                    "compose-save",
                    "SAVE",
                    json!({"name": name, "content": content}),
                    question,
                    "docker",
                    window,
                    cx,
                );
            }));
        let question = self.trf("cmAskApply", &[("name", project.clone())]);
        let apply = self.ask_button(
            format!("cm-apply-{id}"),
            self.tr("cmApply"),
            id,
            "compose-apply",
            "APPLY",
            json!({"name": project}),
            question,
            "docker",
            cx,
        );
        let close = ui::button(SharedString::from(format!("cm-close-{id}")))
            .ghost()
            .label(self.tr("collapse"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.compose_edit.remove(&id);
                cx.notify();
            }));
        let body = vec![
            ui::muted(cx, self.tr("cmHow")).into_any_element(),
            Editor::new(&editor).h(px(420.)).into_any_element(),
            ui::row()
                .child(save)
                .child(apply)
                .child(close)
                .into_any_element(),
        ];
        let title = self.trf("cmFile", &[("name", project)]);
        Some(ui::card(cx, Some(title), body).into_any_element())
    }
}
