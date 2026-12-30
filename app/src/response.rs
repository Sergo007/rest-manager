//! What came back: the status line, and the body, the headers, the tests and what was sent.

use crate::app::{Workspace, size_text, time_text};
use crate::code_edit::{self, Look};
use crate::request::chip;
use crate::selectable::selectable;
use crate::tab::{Answer, Target};
use crate::theme;
use crate::ui::{self, Kind, Tone};
use crate::widgets::Opt;
use gpui::{AnyElement, Context, Div, FontWeight, SharedString, Window, div, prelude::*, px};
use std::path::PathBuf;
use std::rc::Rc;

/// The tone of a status code.
fn tone(code: u16) -> Tone {
    match code {
        200..=299 => Tone::Success,
        300..=399 => Tone::Accent,
        400..=499 => Tone::Warning,
        _ => Tone::Error,
    }
}

/// What the panel shows: an answer that came back, or a saved one.
struct Shown {
    code: u16,
    reason: String,
    time: Option<std::time::Duration>,
    size: usize,
    headers: Vec<(String, String)>,
    /// The saved answer's name.
    example: Option<String>,
}

impl Workspace {
    fn shown(&self, id: u64) -> Option<Shown> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        if let (Some(index), Target::Request { coll, item }) = (tab.example, tab.target) {
            let example = self.coll(coll)?.data.find(item)?.response.as_ref()?.get(index)?;
            return Some(Shown {
                code: example.code.unwrap_or(0),
                reason: example.status.clone().unwrap_or_default(),
                time: None,
                size: example.body_text().len(),
                headers: example.header.iter().flatten().map(|pair| (pair.key(), pair.value())).collect(),
                example: Some(example.name.clone().unwrap_or_else(|| "Example".into())),
            });
        }
        let response = tab.outcome.as_ref()?.response.as_ref()?;
        Some(Shown {
            code: response.code,
            reason: response.reason.clone(),
            time: Some(response.time),
            size: response.body.len(),
            headers: response.headers.clone(),
            example: None,
        })
    }

    /// The body as it is shown, to the clipboard.
    fn copy_body(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(text) = self.tabs.iter().find(|tab| tab.id == id).map(|tab| tab.viewer.text()) {
            self.copy(text, cx);
        }
    }

    /// The body as it came, to a file the person names.
    fn save_body(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(response) = self.tabs.iter().find(|tab| tab.id == id).and_then(|tab| tab.outcome.as_ref()).and_then(|o| o.response.as_ref()) else {
            return;
        };
        let bytes = response.body.clone();
        let extension = match response.media_type().as_str() {
            media if media.contains("json") => "json",
            media if media.contains("html") => "html",
            media if media.contains("xml") => "xml",
            "application/pdf" => "pdf",
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "text/csv" => "csv",
            media if media.starts_with("text/") => "txt",
            _ => "bin",
        };
        let folder = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let chosen = cx.prompt_for_new_path(&folder, Some(&format!("response.{extension}")));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = chosen.await {
                let written = std::fs::write(&path, bytes.as_slice());
                let _ = this.update(cx, |this, cx| match written {
                    Ok(()) => this.toast(Tone::Success, format!("Saved to {}", path.display()), cx),
                    Err(error) => this.toast(Tone::Error, format!("{} could not be written: {error}", path.display()), cx),
                });
            }
        })
        .detach();
    }

    /// Keeps the answer with the request in the collection, as Postman's "Save as example" does.
    fn save_example(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else { return };
        let Target::Request { coll, item } = tab.target else {
            self.toast(Tone::Warning, "Save the request to a collection first: an example is kept with its request.", cx);
            return;
        };
        let Some(response) = tab.outcome.as_ref().and_then(|outcome| outcome.response.clone()) else { return };
        let name = format!("{} {}", response.code, if response.reason.is_empty() { "response" } else { &response.reason });
        let mut example = postman_collection::Response {
            name: Some(name.clone()),
            original_request: Some(self.request_of(tab)),
            status: Some(response.reason.clone()),
            code: Some(response.code),
            header: Some(response.headers.iter().map(|(key, value)| postman_collection::Pair::new(key, value)).collect()),
            body: Some(serde_json::Value::String(response.text())),
            ..Default::default()
        };
        let language = match response.media_type() {
            media if media.contains("json") => "json",
            media if media.contains("html") => "html",
            media if media.contains("xml") => "xml",
            _ => "text",
        };
        example.extra.insert("_postman_previewlanguage".into(), language.into());
        example.extra.insert("cookie".into(), serde_json::json!([]));
        let Some(found) = self.coll_mut(coll).and_then(|c| c.data.find_mut(item)) else { return };
        found.response.get_or_insert_with(Vec::new).push(example);
        match self.write_collection(coll) {
            Ok(()) => {
                if let Some(tab) = self.tab_by_id(id) {
                    tab.examples.push(name);
                }
                self.toast(Tone::Success, "Saved as an example of the request.", cx);
            }
            Err(error) => self.toast(Tone::Error, error, cx),
        }
    }
}

pub fn panel(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let frame = || div().flex().flex_col().flex_1().min_h_0().bg(t.editor);
    let examples = tab.examples.clone();
    let shown = this.shown(id);
    let tab = this.tabs.iter().find(|tab| tab.id == id).expect("the tab was just found");

    // A request that is out.
    if let Some(sending) = &tab.sending {
        let elapsed = sending.started.elapsed();
        return frame().items_center().justify_center().gap(px(10.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(t.muted)
                .child(ui::spinning("refresh", 14., t.accent, "sending"))
                .child(format!("Sending…  {:.1} s", elapsed.as_secs_f32())),
        )
        .child(ui::button("cancel", "Cancel", Kind::Default, &t).on_click(cx.listener(move |this, _, _, cx| this.send(id, cx))));
    }

    let outcome = tab.outcome.as_ref();
    let error = outcome.and_then(|outcome| outcome.error.clone()).filter(|_| tab.example.is_none());
    let tests: Vec<rest_engine::Test> = outcome.map(|outcome| outcome.tests.clone()).unwrap_or_default();
    let (answer, pretty, has_sent) = (tab.answer, tab.pretty, outcome.is_some_and(|outcome| outcome.sent.is_some()));

    let examples_button = (!examples.is_empty()).then(|| {
        let count = examples.len();
        ui::button("examples", format!("Examples ({count})"), Kind::Ghost, &t)
            .tooltip(ui::tip("The answers saved with the request"))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return };
                let options: Vec<Opt> = tab.examples.iter().enumerate().map(|(index, name)| Opt::new(index.to_string(), name.clone())).collect();
                this.open_menu(
                    "examples",
                    options,
                    300.,
                    event.position(),
                    Rc::new(move |this, option, _, cx| {
                        let Ok(index) = option.value.parse::<usize>() else { return };
                        if let Some(tab) = this.tab_by_id(id) {
                            tab.example = Some(index);
                            tab.answer = Answer::Body;
                        }
                        this.show_answer(id);
                        cx.notify();
                    }),
                    window,
                    cx,
                );
            }))
    });

    let Some(shown) = shown else {
        // Nothing came back: never sent, or it failed before an answer.
        let mut out = frame();
        if let Some(error) = error {
            out = out.child(div().p(px(12.)).child(ui::banner(error, Tone::Error, &t)));
            if has_sent {
                let sent = code_edit::view(format!("t{id}:sent"), move |this| this.tab_by_id(id).map(|tab| &mut tab.sent_view), Look::default(), window, cx, this);
                out = out.child(div().px(px(12.)).child(ui::caption("What was sent", &t))).child(sent);
            }
            return out;
        }
        return out.child(
            ui::empty("send", "No response yet", if cfg!(target_os = "macos") { "Send the request: ⌘↵" } else { "Send the request: Ctrl+Enter" }, &t)
                .children(examples_button.map(|button| div().pt(px(8.)).child(button))),
        );
    };

    let passed = tests.iter().filter(|test| test.passed).count();
    let tests_mark = (!tests.is_empty()).then(|| SharedString::from(format!("{passed}/{}", tests.len())));
    let mut bar = div().flex().flex_none().items_center().gap(px(2.)).h(px(32.)).px(px(6.)).border_b_1().border_color(t.border_variant);
    let pick = |answer: Answer| {
        cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            if let Some(tab) = this.tab_by_id(id) {
                tab.answer = answer;
            }
            cx.notify();
        })
    };
    bar = bar
        .child(chip("answer-body", "Body", answer == Answer::Body, None, this).on_click(pick(Answer::Body)))
        .child(
            chip("answer-headers", "Headers", answer == Answer::Headers, Some(shown.headers.len().to_string().into()), this)
                .on_click(pick(Answer::Headers)),
        )
        .child(
            chip("answer-tests", "Tests", answer == Answer::Tests, tests_mark, this)
                .when(passed < tests.len(), |d| d.text_color(t.error))
                .on_click(pick(Answer::Tests)),
        )
        .child(chip("answer-request", "Request", answer == Answer::Request, None, this).on_click(pick(Answer::Request)))
        .child(div().flex_1());
    if let Some(name) = &shown.example {
        bar = bar.child(ui::badge(format!("example: {name}"), Tone::Neutral, &t)).child(
            ui::icon_button("example-close", "x", "Back to the answer that came", Tone::Neutral, &t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(tab) = this.tab_by_id(id) {
                    tab.example = None;
                }
                this.show_answer(id);
                cx.notify();
            })),
        );
    }
    bar = bar.child(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(6.))
            .text_size(px(theme::SMALL))
            .child(
                div()
                    .px(px(6.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS))
                    .bg(tone(shown.code).background(&t))
                    .text_color(tone(shown.code).text(&t))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} {}", shown.code, shown.reason)),
            )
            .children(shown.time.map(|time| div().text_color(t.muted).child(time_text(time))))
            .child(div().text_color(t.muted).child(size_text(shown.size))),
    );
    bar = bar.children(examples_button);
    if shown.example.is_none() {
        bar = bar.child(
            ui::icon_button("save-example", "save", "Save as an example of the request", Tone::Neutral, &t)
                .on_click(cx.listener(move |this, _, _, cx| this.save_example(id, cx))),
        );
    }

    let content: AnyElement = match answer {
        Answer::Body => {
            let tools = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(12.))
                .child(ui::checkbox("pretty", pretty, "Pretty", &t).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tab) = this.tab_by_id(id) {
                        tab.pretty = !tab.pretty;
                    }
                    this.show_answer(id);
                    cx.notify();
                })))
                .child(div().flex_1())
                .child(ui::icon_button("copy-body", "copy", "Copy the body", Tone::Neutral, &t).on_click(cx.listener(move |this, _, _, cx| this.copy_body(id, cx))))
                .when(shown.example.is_none(), |d| {
                    d.child(
                        ui::icon_button("save-body", "download", "Save the body to a file", Tone::Neutral, &t)
                            .on_click(cx.listener(move |this, _, _, cx| this.save_body(id, cx))),
                    )
                });
            let viewer = code_edit::view(
                format!("t{id}:viewer"),
                move |this| this.tab_by_id(id).map(|tab| &mut tab.viewer),
                Look { placeholder: "The body is empty.".into(), numbers: true, on_edit: None },
                window,
                cx,
                this,
            );
            div().flex().flex_col().flex_1().min_h_0().child(tools).child(viewer).into_any_element()
        }
        Answer::Headers => {
            let key_width = (width * 0.3).clamp(160., 360.);
            let mut list = div().id("answer-headers-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().py(px(4.));
            for (index, (key, value)) in shown.headers.iter().enumerate() {
                list = list.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(12.))
                        .px(px(12.))
                        .py(px(3.))
                        .font_family(theme::MONO)
                        .text_size(px(theme::SMALL))
                        .when(index % 2 == 1, |d| d.bg(t.surface.opacity(0.5)))
                        .child(div().flex_none().w(px(key_width)).text_color(t.accent).child(selectable(format!("t{id}:hk{index}"), key.clone(), t.selection)))
                        .child(div().flex_1().min_w_0().child(selectable(format!("t{id}:hv{index}"), value.clone(), t.selection))),
                );
            }
            list.into_any_element()
        }
        Answer::Tests => {
            if tests.is_empty() {
                ui::empty("flask", "No tests ran", "A post-response script adds them: pm.test(\"name\", () => { … }).", &t).into_any_element()
            } else {
                let mut list = div().id("answer-tests-list").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().py(px(6.)).gap(px(2.));
                for (index, test) in tests.iter().enumerate() {
                    let (label, tone) = match (test.skipped, test.passed) {
                        (true, _) => ("SKIPPED", Tone::Neutral),
                        (_, true) => ("PASSED", Tone::Success),
                        _ => ("FAILED", Tone::Error),
                    };
                    list = list.child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(3.))
                            .text_size(px(theme::TEXT))
                            .child(div().flex().flex_none().w(px(62.)).child(ui::badge(label, tone, &t)))
                            .child(
                                div().flex().flex_col().flex_1().min_w_0().child(SharedString::from(test.name.clone())).when(!test.error.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .font_family(theme::MONO)
                                            .text_size(px(theme::SMALL))
                                            .text_color(t.error)
                                            .child(selectable(format!("t{id}:test{index}"), test.error.clone(), t.selection)),
                                    )
                                }),
                            ),
                    );
                }
                list.into_any_element()
            }
        }
        Answer::Request => {
            let sent = code_edit::view(format!("t{id}:sent"), move |this| this.tab_by_id(id).map(|tab| &mut tab.sent_view), Look::default(), window, cx, this);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(div().flex_none().px(px(12.)).py(px(6.)).text_size(px(theme::TINY)).text_color(t.placeholder).child(
                    "What went out, after the scripts and with the variables filled in. Host, Content-Length and Accept-Encoding are added by the connection.",
                ))
                .child(sent)
                .into_any_element()
        }
    };
    // A script's error is told above the answer it ran on.
    frame().child(bar).children(error.map(|error| div().px(px(12.)).pt(px(8.)).child(ui::banner(error, Tone::Warning, &t)))).child(content)
}
