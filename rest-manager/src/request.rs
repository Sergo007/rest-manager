//! A tab's page: for a request its name, address, sections (params, authorization, headers,
//! body, scripts) and under them what came back; for a collection, a folder or an environment
//! what it is set up with.

use crate::app::{Drag, Workspace, method_colour, run};
use crate::code_edit::{self, Look, Syntax};
use crate::tab::{Section, Table, Target, dirty};
use crate::theme;
use crate::ui::{self, Kind, Tone};
use crate::widgets::{Input, Opt, opts};
use gpui::{AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, div, prelude::*, px};
use std::rc::Rc;

const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// A section's tab, or a choice among a few: text that is underlined when it is the one shown.
pub fn chip(id: impl Into<SharedString>, label: impl Into<SharedString>, on: bool, mark: Option<SharedString>, this: &Workspace) -> Stateful<Div> {
    let t = this.theme;
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(28.))
        .px(px(8.))
        .cursor_pointer()
        .text_size(px(theme::TEXT))
        .text_color(if on { t.text } else { t.muted })
        .border_b_2()
        .border_color(if on { t.accent } else { t.accent.opacity(0.) })
        .hover(move |s| s.text_color(t.text))
        .child(label.into())
        .when_some(mark, |d, mark| {
            d.child(if mark.is_empty() {
                // Something is there: a dot.
                div().size(px(6.)).rounded_full().bg(t.success).into_any_element()
            } else {
                div().text_size(px(theme::TINY)).text_color(t.success).child(mark).into_any_element()
            })
        })
}

fn label(text: &'static str, this: &Workspace) -> Div {
    div().flex_none().w(px(110.)).text_size(px(theme::SMALL)).text_color(this.theme.muted).child(text)
}

/// The page of the tab that is shown.
pub fn page(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let t = this.theme;
    let Some(tab) = this.tab() else {
        return ui::empty("send", "No request is open", "Open one from the sidebar, find it with ⌘K, or start a new one with ⌘T.", &t)
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .pt(px(10.))
                    .child(
                        ui::button("empty-new", "New request", Kind::Primary, &t)
                            .on_click(cx.listener(|this, _, window, cx| this.new_request(None, window, cx))),
                    )
                    .child(
                        ui::button("empty-import", "Import from Postman…", Kind::Default, &t)
                            .on_click(cx.listener(|this, _, _, cx| this.import_dialog(cx))),
                    ),
            )
            .into_any_element();
    };
    let (id, target, section) = (tab.id, tab.target, tab.section);
    let width = this.page_width(window);
    let head = head(this, id, width, window, cx);
    if !target.is_request() {
        let body = section_body(this, id, section, width, window, cx);
        return div().flex().flex_col().flex_1().min_h_0().child(head).child(sections(this, id, cx)).child(body).into_any_element();
    }
    let address = address(this, id, width, window, cx);
    let top = this.page_height(window) * this.settings.split;
    let body = section_body(this, id, section, width, window, cx);
    let answer = crate::response::panel(this, id, width, window, cx);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(div().flex().flex_col().flex_none().h(px(top)).min_h_0().child(head).child(address).child(sections(this, id, cx)).child(body))
        .child(div().flex_none().border_t_1().border_color(t.border).child(this.handle(Drag::Split, cx)))
        .child(answer)
        .into_any_element()
}

/// Where the tab's thing is, its name, and Save.
fn head(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let (target, is_dirty) = (tab.target, tab.dirty);
    let mut trail: Vec<String> = Vec::new();
    match target {
        Target::Request { coll, item } | Target::Folder { coll, item } => {
            if let Some(c) = this.coll(coll) {
                trail.push(c.data.info.name.clone());
                trail.extend(c.data.ancestors(item).unwrap_or_default().iter().map(|folder| folder.name.clone()));
            }
        }
        Target::Scratch => trail.push("Not saved in a collection".into()),
        Target::Collection { .. } => trail.push("Collection".into()),
        Target::Environment { .. } => trail.push("Environment".into()),
        Target::Globals => trail.push("Variables every request sees".into()),
        Target::Certificates => trail.push("Settings".into()),
    }
    let trail_text: SharedString = trail.join("  /  ").into();
    let name_key = tab.key("name");
    let used = match target {
        Target::Environment { env } => Some(this.environment().is_some_and(|e| e.id == env)),
        _ => None,
    };
    let name_width = (width - 420.).clamp(160., 420.);
    let name: AnyElement = if matches!(target, Target::Globals | Target::Certificates) {
        div().font_weight(FontWeight::SEMIBOLD).child(this.tab_name(tab)).into_any_element()
    } else {
        this.input(&name_key, "Name", Input { width: Some(name_width), on_edit: Some(dirty(id)), on_enter: Some(run(move |this, window, cx| this.save_tab(id, window, cx))), ..Default::default() }, window, cx)
            .into_any_element()
    };
    let save_label = if target == Target::Scratch { "Save to a collection…" } else { "Save" };
    let mut save = ui::button("save", save_label, if is_dirty || target == Target::Scratch { Kind::Default } else { Kind::Ghost }, &t)
        .tooltip(ui::tip(if cfg!(target_os = "macos") { "⌘S" } else { "Ctrl+S" }))
        .on_click(cx.listener(move |this, _, window, cx| this.save_tab(id, window, cx)));
    if !is_dirty && target != Target::Scratch {
        save = ui::disabled(save);
    }
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .pt(px(10.))
        .pb(px(6.))
        .child(div().flex_none().max_w(px((width - name_width - 240.).max(60.))).truncate().text_size(px(theme::SMALL)).text_color(t.placeholder).child(trail_text))
        .child(name)
        .when(is_dirty, |d| d.child(ui::badge("edited", Tone::Warning, &t)))
        .child(div().flex_1())
        .when_some(used, |d, used| {
            d.child(if used {
                ui::badge("in use", Tone::Accent, &t).into_any_element()
            } else {
                ui::button("use-environment", "Use for requests", Kind::Default, &t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Target::Environment { env } = target {
                            if let Some(file) = this.environments.iter().find(|e| e.id == env).map(|e| crate::app::file_name(&e.path)) {
                                this.use_environment(&file, cx);
                            }
                        }
                    }))
                    .into_any_element()
            })
        })
        .when(target.is_request(), |d| {
            d.child(
                ui::icon_button("copy-curl", "terminal", "Copy as a curl command", Tone::Neutral, &t).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(command) = this.curl_of(id) {
                        this.copy(command, cx);
                    }
                })),
            )
        })
        .child(save)
}

/// The method, the address and Send; under them the address with its variables filled in.
fn address(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let (method, sending, url_key, coll) = (tab.method.clone(), tab.sending.is_some(), tab.key("url"), tab.target.coll());
    let variables: Vec<(String, String)> = tab.path.iter().map(|row| (this.raw_text(&tab.cell(row.id, 'k')), this.raw_text(&tab.cell(row.id, 'v')))).collect();
    let colour = method_colour(&method, &t);
    let select = this.select(
        &format!("t{id}:method"),
        Some(method.clone().into()),
        "GET",
        Some(104.),
        opts(METHODS),
        true,
        None,
        Rc::new(move |this, option, _, cx| {
            let method = option.value.trim().to_uppercase();
            if !method.is_empty() && method.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
                this.edit_tab(id, cx, |tab| tab.method = method);
            }
        }),
        window,
        cx,
    );
    let field = this.input(
        &url_key,
        "https://api.example.com/v1/things  ·  or paste a curl command",
        Input {
            width: Some((width - 24. - 104. - 96. - 16.).max(160.)),
            mono: true,
            on_edit: Some(run(move |this, _, cx| this.url_edited(id, cx))),
            on_enter: Some(run(move |this, _, cx| this.send(id, cx))),
            ..Default::default()
        },
        window,
        cx,
    );
    // What the address becomes: the variables that have values, and those that have none.
    let raw = this.raw_text(&url_key);
    let scopes = this.scopes(coll);
    let with_path = postman_collection::url::with_path_variables(&raw, |name| {
        variables.iter().find(|(key, value)| key == name && !value.is_empty()).map(|(_, value)| value.clone())
    });
    let filled = scopes.fill(&with_path);
    let missing: Vec<String> = postman_collection::vars::find(&filled).into_iter().map(|(_, name)| name.to_string()).filter(|name| !name.starts_with('$')).collect();
    let preview = (filled != raw || !missing.is_empty()).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(112.))
            .pt(px(3.))
            .font_family(theme::MONO)
            .text_size(px(theme::TINY))
            .child(div().min_w_0().truncate().text_color(t.placeholder).child(SharedString::from(filled.clone())))
            .when(!missing.is_empty(), |d| {
                d.child(
                    div().flex_none().text_color(t.error).font_family(theme::FONT).child(format!(
                        "no value for {}",
                        missing.iter().map(|name| format!("{{{{{name}}}}}")).collect::<Vec<_>>().join(", ")
                    )),
                )
            })
    });
    let send = if sending {
        ui::button("send", "Cancel", Kind::Default, &t)
    } else {
        ui::button("send", "Send", Kind::Primary, &t).tooltip(ui::tip(if cfg!(target_os = "macos") { "⌘↵" } else { "Ctrl+Enter" }))
    };
    div().flex().flex_col().flex_none().px(px(12.)).pb(px(6.)).child(
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().text_color(colour).font_weight(FontWeight::SEMIBOLD).child(select))
            .child(field)
            .child(send.w(px(88.)).on_click(cx.listener(move |this, _, _, cx| this.send(id, cx)))),
    )
    .children(preview)
}

/// The row of the page's sections.
fn sections(this: &mut Workspace, id: u64, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let count = |table: Table| {
        let rows = tab
            .rows(table)
            .iter()
            .filter(|row| row.on && !(this.raw_text(&tab.cell(row.id, 'k')).is_empty() && this.raw_text(&tab.cell(row.id, 'v')).is_empty()))
            .count();
        (rows > 0).then(|| SharedString::from(rows.to_string()))
    };
    let dot = |there: bool| there.then(|| SharedString::from(""));
    let scripts = dot(!tab.pre.is_blank() || !tab.post.is_blank());
    let auth = dot(!matches!(tab.auth.as_str(), "inherit" | "noauth"));
    let certificate = dot(tab.cert != "inherit");
    let all: Vec<(Section, &'static str, Option<SharedString>)> = match tab.target {
        Target::Request { .. } | Target::Scratch => vec![
            (Section::Params, "Params", count(Table::Query).or(count(Table::Path).map(|_| "".into()))),
            (Section::Auth, "Authorization", auth),
            (Section::Headers, "Headers", count(Table::Headers)),
            (Section::Body, "Body", dot(tab.body_mode != "none")),
            (Section::Certificate, "Certificate", certificate),
            (Section::Scripts, "Scripts", scripts),
            (Section::Overview, "Docs", dot(!tab.description.is_blank())),
        ],
        Target::Collection { .. } => vec![
            (Section::Overview, "Overview", None),
            (Section::Variables, "Variables", count(Table::Variables)),
            (Section::Auth, "Authorization", auth),
            (Section::Certificate, "Certificate", certificate),
            (Section::Scripts, "Scripts", scripts),
        ],
        Target::Folder { .. } => vec![
            (Section::Overview, "Overview", None),
            (Section::Auth, "Authorization", auth),
            (Section::Certificate, "Certificate", certificate),
            (Section::Scripts, "Scripts", scripts),
        ],
        Target::Certificates => {
            let count = tab.hosts.len();
            vec![(Section::Certificate, "By host", (count > 0).then(|| SharedString::from(count.to_string())))]
        }
        Target::Environment { .. } | Target::Globals => vec![(Section::Variables, "Variables", count(Table::Variables))],
    };
    let shown = tab.section;
    let mut row = div().flex().flex_none().items_center().gap(px(2.)).px(px(6.)).border_b_1().border_color(t.border_variant);
    for (section, name, mark) in all {
        row = row.child(chip(format!("section-{name}"), name, section == shown, mark, this).on_click(cx.listener(move |this, _, _, cx| {
            if let Some(tab) = this.tab_by_id(id) {
                tab.section = section;
            }
            this.remember_view(id);
            cx.notify();
        })));
    }
    if tab.target.is_request() {
        // The cookies are every request's: the link opens them, and counts those this address carries.
        let carried = this.cookies_of_tab(id).map(|(_, count)| count).filter(|count| *count > 0).map(|count| SharedString::from(count.to_string()));
        row = row.child(div().flex_1()).child(
            chip("open-cookies", "Cookies", false, carried, this)
                .tooltip(ui::tip("The cookies servers set, to see, add and delete. The number is how many this address is sent with"))
                .on_click(cx.listener(|this, _, window, cx| this.open_cookies(window, cx))),
        );
    }
    row
}

fn section_body(this: &mut Workspace, id: u64, section: Section, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let t = this.theme;
    let scroll = |name: &'static str| div().id(name).flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(12.)).py(px(10.)).gap(px(10.));
    match section {
        Section::Params => {
            let query = table(this, id, Table::Query, width, "Parameter", "Value", window, cx);
            let has_path = this.tabs.iter().find(|tab| tab.id == id).is_some_and(|tab| !tab.path.is_empty());
            let path = has_path.then(|| table(this, id, Table::Path, width, "Variable", "Value", window, cx));
            scroll("params")
                .child(ui::caption("Query parameters", &t))
                .child(query)
                .when_some(path, |d, path| {
                    d.child(ui::caption("Path variables", &t).pt(px(6.)))
                        .child(div().text_size(px(theme::TINY)).text_color(t.placeholder).child("The :name segments of the address."))
                        .child(path)
                })
                .into_any_element()
        }
        Section::Headers => {
            let headers = table(this, id, Table::Headers, width, "Header", "Value", window, cx);
            scroll("headers")
                .child(headers)
                .child(div().text_size(px(theme::TINY)).text_color(t.placeholder).child(
                    "User-Agent, Accept, Content-Type (from the body) and Authorization (from the Authorization section) are added when they are not set here.",
                ))
                .into_any_element()
        }
        Section::Variables => {
            let variables = table(this, id, Table::Variables, width, "Variable", "Value", window, cx);
            scroll("variables")
                .child(variables)
                .child(div().text_size(px(theme::TINY)).text_color(t.placeholder).child("Written {{name}} in an address, a header, a body or another variable."))
                .into_any_element()
        }
        Section::Auth => scroll("auth").child(auth(this, id, width, window, cx)).into_any_element(),
        Section::Certificate => {
            let hosts = this.tabs.iter().find(|tab| tab.id == id).is_some_and(|tab| tab.target == Target::Certificates);
            let content = if hosts { host_certificates(this, id, width, window, cx) } else { certificate(this, id, width, window, cx) };
            scroll("certificate").child(content).into_any_element()
        }
        Section::Body => body(this, id, width, window, cx).into_any_element(),
        Section::Scripts => scripts(this, id, window, cx).into_any_element(),
        Section::Overview => {
            let editor = code_edit::view(
                format!("t{id}:description"),
                move |this| this.tab_by_id(id).map(|tab| &mut tab.description),
                Look { placeholder: "What this is for. Markdown, as Postman keeps it.".into(), numbers: false, on_edit: Some(dirty(id)) },
                window,
                cx,
                this,
            );
            div().flex().flex_col().flex_1().min_h_0().px(px(12.)).py(px(10.)).gap(px(6.)).child(ui::caption("Description", &t)).child(boxed(editor, this)).into_any_element()
        }
    }
}

/// An editor in a bordered box that fills what is left.
fn boxed(editor: impl IntoElement, this: &Workspace) -> Div {
    let t = this.theme;
    div().flex().flex_col().flex_1().min_h(px(60.)).rounded(px(theme::RADIUS)).border_1().border_color(t.border).bg(t.editor).py(px(4.)).child(editor)
}

/// A table of rows: a checkbox, the key, the value, a description, and a button to delete.
fn table(
    this: &mut Workspace,
    id: u64,
    which: Table,
    width: f32,
    key_hint: &'static str,
    value_hint: &'static str,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let rows: Vec<(u64, bool, bool)> = tab.rows(which).iter().map(|row| (row.id, row.on, row.file)).collect();
    let cell = |row: u64, part: char| format!("t{id}:r{row}:{part}");
    let fixed = which == Table::Path;
    let form = which == Table::Form;
    // What is left of the page's width for the three columns.
    let inner = (width - 24. - 30. - 30. - if form { 64. } else { 0. } - 2.).max(240.);
    let (key_w, value_w, note_w) = (inner * 0.28, inner * 0.44, inner * 0.28);
    let column = |w: f32| div().flex().flex_none().items_center().w(px(w)).h_full().px(px(8.)).border_r_1().border_color(t.border_variant);
    let mut out = div().flex().flex_col().flex_none().rounded(px(theme::RADIUS)).border_1().border_color(t.border_variant);
    out = out.child(
        div()
            .flex()
            .h(px(24.))
            .bg(t.surface)
            .text_size(px(theme::TINY))
            .text_color(t.placeholder)
            .child(div().flex_none().w(px(30.)))
            .child(column(key_w).child(key_hint))
            .when(form, |d| d.child(column(64.).child("Kind")))
            .child(column(value_w).child(value_hint))
            .child(div().flex().items_center().px(px(8.)).child("Description")),
    );
    let count = rows.len();
    for (index, (row, on, file)) in rows.into_iter().enumerate() {
        // The empty row at the end is where a new one is typed: it has nothing to switch or delete.
        let ghost = !fixed && index + 1 == count;
        let edited = Some(run(move |this, _, cx| this.row_edited(id, which, cx)));
        let key = this.input(
            &cell(row, 'k'),
            if ghost { key_hint } else { "" },
            Input { width: Some(key_w - 16.), bare: true, readonly: fixed, opens: true, marks: true, on_edit: edited.clone(), ..Default::default() },
            window,
            cx,
        );
        let value = this.input(
            &cell(row, 'v'),
            if ghost { if file { "Path of the file" } else { value_hint } } else { "" },
            Input {
                width: Some(value_w - 16. - if file { 26. } else { 0. }),
                bare: true,
                mono: true,
                // A file's path is one line, and its cell has a button to choose it.
                opens: !file,
                marks: true,
                lines: true,
                on_edit: edited.clone(),
                ..Default::default()
            },
            window,
            cx,
        );
        let note =
            this.input(&cell(row, 'd'), "", Input { width: Some(note_w - 16.), bare: true, opens: true, on_edit: edited, ..Default::default() }, window, cx);
        let check = div()
            .id(gpui::ElementId::NamedInteger(format!("t{id}:on").into(), row))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(30.))
            .h_full()
            .when(!ghost && !fixed, |d| {
                d.cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(14.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if on { t.accent } else { t.border })
                            .bg(if on { t.accent } else { t.element })
                            .when(on, |d| d.child(ui::icon("check", 11., t.on_accent))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_row(id, which, row, cx)))
            });
        let kind = form.then(|| {
            column(64.).child(
                div()
                    .id(gpui::ElementId::NamedInteger(format!("t{id}:kind").into(), row))
                    .px(px(4.))
                    .rounded(px(theme::RADIUS))
                    .cursor_pointer()
                    .text_size(px(theme::SMALL))
                    .text_color(if file { t.accent } else { t.muted })
                    .hover(move |s| s.bg(t.element_hover))
                    .child(if file { "File" } else { "Text" })
                    .tooltip(ui::tip("A text field, or a file that is uploaded"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_tab(id, cx, |tab| {
                            if let Some(found) = tab.form.iter_mut().find(|r| r.id == row) {
                                found.file = !found.file;
                            }
                        });
                    })),
            )
        });
        let value_key = cell(row, 'v');
        out = out.child(
            div()
                .flex()
                .h(px(theme::ROW))
                .border_t_1()
                .border_color(t.border_variant)
                .when(!on, |d| d.opacity(0.5))
                .child(check)
                .child(column(key_w).child(key))
                .children(kind)
                .child(column(value_w).child(value).when(file, |d| {
                    d.child(
                        ui::icon_button(SharedString::from(format!("t{id}:pick{row}")), "folder-open", "Choose a file", Tone::Neutral, &t)
                            .on_click(cx.listener(move |this, _, _, cx| this.pick_file(id, value_key.clone(), cx))),
                    )
                }))
                .child(div().flex().flex_1().min_w_0().items_center().px(px(8.)).child(note))
                .child(div().flex().flex_none().items_center().justify_center().w(px(30.)).when(!ghost && !fixed, |d| {
                    d.child(
                        ui::icon_button(SharedString::from(format!("t{id}:del{row}")), "x", "Remove the row", Tone::Neutral, &t)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_row(id, which, row, cx))),
                    )
                })),
        );
    }
    out
}

impl Workspace {
    /// Asks for a file and puts its path into a field.
    fn pick_file(&mut self, tab: u64, key: String, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(path) = paths.first() {
                        this.set_text(&key, &path.to_string_lossy(), cx);
                        this.edit_tab(tab, cx, |_| {});
                        // A cell of the form's table; the other fields a file is chosen for are not rows.
                        if key.ends_with(":v") {
                            this.row_edited(tab, Table::Form, cx);
                        }
                    }
                });
            }
        })
        .detach();
    }
}

const AUTH: &[(&str, &str)] =
    &[("inherit", "Inherit from the parent"), ("noauth", "No authorization"), ("bearer", "Bearer token"), ("basic", "Basic"), ("apikey", "API key")];

fn auth(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let (kind, placed, target) = (tab.auth.clone(), tab.auth_in.clone(), tab.target);
    let key = |name: &str| format!("t{id}:auth:{name}");
    let inherits = !matches!(target, Target::Collection { .. });
    let mut options: Vec<Opt> = AUTH.iter().filter(|(value, _)| inherits || *value != "inherit").map(|(value, label)| Opt::new(*value, *label)).collect();
    let known = AUTH.iter().find(|(value, _)| *value == kind).map(|(_, label)| label.to_string());
    if known.is_none() {
        options.push(Opt::new(kind.clone(), format!("{kind} (as the file has it)")));
    }
    let current: SharedString = known.unwrap_or_else(|| format!("{kind} (as the file has it)")).into();
    let select = this.select(
        &format!("t{id}:auth-kind"),
        Some(current),
        "",
        Some(260.),
        Rc::new(options),
        false,
        None,
        Rc::new(move |this, option, _, cx| {
            let value = option.value.to_string();
            this.edit_tab(id, cx, |tab| tab.auth = value);
        }),
        window,
        cx,
    );
    let field_width = (width - 24. - 120.).clamp(200., 560.);
    let field = |this: &mut Workspace, name: &'static str, text: &'static str, hint: &'static str, window: &mut Window, cx: &mut Context<Workspace>| {
        let input = this.input(&key(name), hint, Input { width: Some(field_width), mono: true, on_edit: Some(dirty(id)), ..Default::default() }, window, cx);
        div().flex().items_center().gap(px(10.)).child(label(text, this)).child(input)
    };
    let mut out = div().flex().flex_col().gap(px(8.)).child(div().flex().items_center().gap(px(10.)).child(label("Type", this)).child(select));
    out = match kind.as_str() {
        "inherit" => {
            // What it comes to: the nearest folder's, or the collection's.
            let from = match target {
                Target::Request { coll, item } | Target::Folder { coll, item } => this.coll(coll).map(|c| {
                    let folders = c.data.ancestors(item).unwrap_or_default();
                    match folders.iter().rev().find(|folder| folder.auth.is_some()) {
                        Some(folder) => format!("{} of the folder {}", folder.auth.as_ref().map(|a| a.kind()).unwrap_or_default(), folder.name),
                        None => match &c.data.auth {
                            Some(auth) => format!("{} of the collection {}", auth.kind(), c.data.info.name),
                            None => format!("none: neither the collection {} nor a folder sets any", c.data.info.name),
                        },
                    }
                }),
                _ => None,
            };
            out.child(div().text_size(px(theme::SMALL)).text_color(t.muted).child(match from {
                Some(from) => format!("In effect: {from}."),
                None => "A request in no collection has nothing to inherit: it is sent without authorization.".to_string(),
            }))
        }
        "bearer" => out.child(field(this, "token", "Token", "{{token}}", window, cx)).child(note("Sent as  Authorization: Bearer <token>.", this)),
        "basic" => out
            .child(field(this, "username", "Username", "", window, cx))
            .child(field(this, "password", "Password", "", window, cx))
            .child(note("Sent as  Authorization: Basic <base64 of username:password>.", this)),
        "apikey" => {
            let place = div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(label("Add to", this))
                .child(chip(format!("t{id}:in-header"), "Header", placed != "query", None, this).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_tab(id, cx, |tab| tab.auth_in = "header".into());
                })))
                .child(chip(format!("t{id}:in-query"), "Query parameter", placed == "query", None, this).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_tab(id, cx, |tab| tab.auth_in = "query".into());
                })));
            out.child(field(this, "key", "Key", "X-API-Key", window, cx)).child(field(this, "value", "Value", "{{apiKey}}", window, cx)).child(place)
        }
        "noauth" => out.child(note("Nothing is added to the request.", this)),
        other => out.child(ui::banner(
            format!(
                "Authorization of type \"{other}\" is kept as the file has it, but is not edited here{}.",
                if other == "oauth2" { "; the access token the file holds is sent as a Bearer token" } else { " and is not applied when sending" }
            ),
            Tone::Warning,
            &t,
        )),
    };
    out.child(note("A request that sets the same header itself (a script's pm.request.headers.add too) keeps its own.", this))
}

const CERTIFICATE_FILES: &[(&str, &str, &str)] = &[
    ("crt", "CRT file", "{{certs}}/client.crt  ·  the certificate, as PEM"),
    ("key", "KEY file", "{{certs}}/client.key  ·  its private key"),
    ("pfx", "PFX file", "or one .pfx / .p12 file in place of the two"),
];

/// The fields of a client certificate, whose keys start with `prefix`: the files, each with a
/// button to choose it, and the passphrase.
fn certificate_fields(this: &mut Workspace, id: u64, prefix: &str, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Vec<Div> {
    let t = this.theme;
    let field_width = (width - 24. - 120. - 36.).clamp(200., 560.);
    let mut out = Vec::new();
    for (name, text, hint) in CERTIFICATE_FILES {
        let key = format!("{prefix}{name}");
        let input = this.input(&key, hint, Input { width: Some(field_width), mono: true, on_edit: Some(dirty(id)), ..Default::default() }, window, cx);
        out.push(
            div().flex().items_center().gap(px(10.)).child(label(text, this)).child(input).child(
                ui::icon_button(SharedString::from(format!("{key}:pick")), "folder-open", "Choose a file", Tone::Neutral, &t)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_file(id, key.clone(), cx))),
            ),
        );
    }
    let passphrase = this.input(
        &format!("{prefix}passphrase"),
        "If the key or the PFX file is encrypted",
        Input { width: Some(field_width), mono: true, mask: true, on_edit: Some(dirty(id)), ..Default::default() },
        window,
        cx,
    );
    out.push(div().flex().items_center().gap(px(10.)).child(label("Passphrase", this)).child(passphrase));
    out
}

/// The client certificate of a request, a folder or a collection.
fn certificate(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let (kind, target) = (tab.cert.clone(), tab.target);
    let has_parent = matches!(target, Target::Request { .. } | Target::Folder { .. });
    let whose = match target {
        Target::Collection { .. } => "Every request of the collection is sent with it, unless a folder or the request names another.",
        Target::Folder { .. } => "Every request in the folder is sent with it, unless a folder inside or the request names another.",
        _ => "The request is sent with it, and so is what its scripts send (pm.sendRequest).",
    };
    let inherit = if has_parent { "Inherit from the parent" } else { "By host, from the app's list" };
    let options = vec![Opt::new("inherit", inherit), Opt::new("none", "No client certificate"), Opt::new("own", "Certificate files")];
    let current: SharedString = options.iter().find(|option| option.value == kind).map(|option| option.label.clone()).unwrap_or_default();
    let select = this.select(
        &format!("t{id}:cert-kind"),
        Some(current),
        "",
        Some(260.),
        Rc::new(options),
        false,
        None,
        Rc::new(move |this, option, _, cx| {
            let value = option.value.to_string();
            this.edit_tab(id, cx, |tab| tab.cert = value);
        }),
        window,
        cx,
    );
    let mut out = div().flex().flex_col().gap(px(8.)).child(div().flex().items_center().gap(px(10.)).child(label("Certificate", this)).child(select));
    out = match kind.as_str() {
        "own" => out
            .children(certificate_fields(this, id, &format!("t{id}:cert:"), width, window, cx))
            .child(note(whose, this))
            .child(note(
                "A path may hold {{variables}}: a collection that is shared can name {{certs}}/client.crt, and each machine say where its folder is in an environment. The passphrase is kept in the collection's file as it is typed; {{a variable}} keeps it out of it.",
                this,
            )),
        "none" => out.child(note("No client certificate is shown to the server, whatever the parent or the host's entry says.", this)),
        _ => {
            // What it comes to: the nearest folder's, the collection's, or the host's.
            let effect = match this.cert_inherited(target) {
                Some((found, from)) if found.none => format!("none: {from} says to send without one"),
                Some((found, from)) => format!("{} of {from}", if found.pfx.is_empty() { found.crt } else { found.pfx }),
                None if target.is_request() => {
                    let scopes = this.scopes(target.coll());
                    let address = scopes.fill(&this.raw_text(&format!("t{id}:url")));
                    match rest_engine::host_certificate(&this.host_certificates(&scopes), &address) {
                        Some(entry) => format!("{}, by the host {}", entry.certificate.file(), entry.host),
                        None => "none: neither the collection nor a folder names one, and no certificate by host is for this address".to_string(),
                    }
                }
                None => "the certificate by host of each request's address, if there is one".to_string(),
            };
            out.child(div().text_size(px(theme::SMALL)).text_color(t.muted).child(format!("In effect: {effect}.")))
        }
    };
    out.child(
        div().flex().pt(px(4.)).child(
            ui::button("open-host-certificates", "Certificates by host…", Kind::Ghost, &t)
                .on_click(cx.listener(|this, _, window, cx| this.open_certificates(window, cx))),
        ),
    )
}

/// The client certificates by host, of the settings.
fn host_certificates(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let rows = tab.hosts.clone();
    let field_width = (width - 24. - 120. - 36.).clamp(200., 560.);
    let mut out = div().flex().flex_col().gap(px(10.)).child(note(
        "A request to a host listed here is sent with the host's certificate, unless its collection, a folder or the request itself names one in its Certificate section. Only https addresses; api.example.com is port 443, localhost:8443 names another, *.example.com every host under one.",
        this,
    ));
    if rows.is_empty() {
        out = out.child(div().text_size(px(theme::SMALL)).text_color(t.muted).child("No client certificate by host yet."));
    }
    for row in rows {
        let prefix = format!("t{id}:h{row}:");
        let host = this.input(
            &format!("{prefix}host"),
            "api.example.com  ·  *.example.com  ·  localhost:8443",
            Input { width: Some(field_width), mono: true, on_edit: Some(dirty(id)), ..Default::default() },
            window,
            cx,
        );
        out = out.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(t.border_variant)
                .child(
                    div().flex().items_center().gap(px(10.)).child(label("Host", this)).child(host).child(
                        ui::icon_button(SharedString::from(format!("{prefix}remove")), "trash", "Remove the certificate", Tone::Neutral, &t)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_host_certificate(id, row, cx))),
                    ),
                )
                .children(certificate_fields(this, id, &prefix, width, window, cx)),
        );
    }
    out.child(
        div().flex().child(
            ui::button("add-host-certificate", "Add a certificate", Kind::Default, &t)
                .on_click(cx.listener(move |this, _, window, cx| this.add_host_certificate(id, window, cx))),
        ),
    )
    .child(note("Kept in settings.json, on this machine only. Save (⌘S) to use what was changed.", this))
}

fn note(text: &'static str, this: &Workspace) -> Div {
    div().text_size(px(theme::TINY)).text_color(this.theme.placeholder).child(text)
}

const MODES: &[(&str, &str)] =
    &[("none", "none"), ("formdata", "form-data"), ("urlencoded", "x-www-form-urlencoded"), ("raw", "raw"), ("file", "binary"), ("graphql", "GraphQL")];
const LANGUAGES: &[(&str, &str)] = &[("json", "JSON"), ("text", "Text"), ("xml", "XML"), ("html", "HTML"), ("javascript", "JavaScript")];

fn body(this: &mut Workspace, id: u64, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let (mode, language) = (tab.body_mode.clone(), tab.language.clone());
    let mut bar = div().flex().flex_none().items_center().gap(px(2.)).px(px(6.));
    for (value, name) in MODES {
        bar = bar.child(chip(format!("t{id}:mode-{value}"), *name, mode == *value, None, this).on_click(cx.listener(move |this, _, _, cx| {
            this.edit_tab(id, cx, |tab| {
                // A GraphQL query is not coloured as JSON; a raw body is, when it is JSON.
                tab.body.syntax = if *value == "raw" && tab.language == "json" { Syntax::Json } else { Syntax::Plain };
                tab.body_mode = value.to_string();
            });
        })));
    }
    if mode == "raw" {
        let options: Vec<Opt> = LANGUAGES.iter().map(|(value, name)| Opt::new(*value, *name)).collect();
        let current = LANGUAGES.iter().find(|(value, _)| *value == language).map_or("Text", |(_, name)| name);
        let select = this.select(
            &format!("t{id}:language"),
            Some(current.into()),
            "",
            Some(120.),
            Rc::new(options),
            false,
            None,
            Rc::new(move |this, option, _, cx| {
                let value = option.value.to_string();
                this.edit_tab(id, cx, |tab| {
                    tab.body.syntax = match value.as_str() {
                        "json" => Syntax::Json,
                        "javascript" => Syntax::Js,
                        _ => Syntax::Plain,
                    };
                    tab.language = value;
                });
            }),
            window,
            cx,
        );
        bar = bar.child(div().flex_1()).child(select);
        if language == "json" {
            bar = bar.child(
                ui::button("beautify", "Beautify", Kind::Ghost, &t)
                    .tooltip(ui::tip("Lay the JSON out over lines"))
                    .on_click(cx.listener(move |this, _, _, cx| this.beautify(id, cx))),
            );
        }
    }
    let editor = |this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>, hint: &'static str| {
        code_edit::view(
            format!("t{id}:body"),
            move |this| this.tab_by_id(id).map(|tab| &mut tab.body),
            Look { placeholder: hint.into(), numbers: true, on_edit: Some(dirty(id)) },
            window,
            cx,
            this,
        )
    };
    let content: AnyElement = match mode.as_str() {
        "raw" => {
            let hint = if language == "json" { "{ \"name\": \"{{value}}\" }" } else { "The body, as it is sent" };
            div().flex().flex_col().flex_1().min_h_0().px(px(12.)).pb(px(10.)).child(boxed(editor(this, window, cx, hint), this)).into_any_element()
        }
        "graphql" => {
            let query = editor(this, window, cx, "query { viewer { id } }");
            let variables = code_edit::view(
                format!("t{id}:gql"),
                move |this| this.tab_by_id(id).map(|tab| &mut tab.graphql_variables),
                Look { placeholder: "{ \"id\": 1 }".into(), numbers: true, on_edit: Some(dirty(id)) },
                window,
                cx,
                this,
            );
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(10.))
                .px(px(12.))
                .pb(px(10.))
                .child(div().flex().flex_col().flex_1().min_w_0().gap(px(4.)).child(ui::caption("Query", &t)).child(boxed(query, this)))
                .child(div().flex().flex_col().w(px((width * 0.35).max(200.))).gap(px(4.)).child(ui::caption("Variables (JSON)", &t)).child(boxed(variables, this)))
                .into_any_element()
        }
        "urlencoded" | "formdata" => {
            let which = if mode == "formdata" { Table::Form } else { Table::Urlencoded };
            let rows = table(this, id, which, width, "Field", "Value", window, cx);
            div().id("body-rows").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().px(px(12.)).pb(px(10.)).child(rows).into_any_element()
        }
        "file" => {
            let key = format!("t{id}:file");
            let field = this.input(&key, "Path of the file to send", Input { width: Some((width - 24. - 100.).clamp(200., 720.)), mono: true, on_edit: Some(dirty(id)), ..Default::default() }, window, cx);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .gap(px(8.))
                .px(px(12.))
                .child(
                    div().flex().items_center().gap(px(8.)).child(field).child(
                        ui::button("choose-file", "Choose…", Kind::Default, &t).on_click(cx.listener(move |this, _, _, cx| this.pick_file(id, key.clone(), cx))),
                    ),
                )
                .child(note("The file's bytes are the body. Content-Type is application/octet-stream unless a header sets it.", this))
                .into_any_element()
        }
        _ => ui::empty("file-text", "This request has no body", "Choose what it is made of above.", &t).into_any_element(),
    };
    div().flex().flex_col().flex_1().min_h_0().gap(px(6.)).child(bar).child(content)
}

fn scripts(this: &mut Workspace, id: u64, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let Some(tab) = this.tabs.iter().find(|tab| tab.id == id) else { return div() };
    let (post, target) = (tab.post_shown, tab.target);
    let (has_pre, has_post) = (!tab.pre.is_blank(), !tab.post.is_blank());
    let dot = |there: bool| there.then(|| SharedString::from(""));
    let pick = |post: bool| {
        cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            if let Some(tab) = this.tab_by_id(id) {
                tab.post_shown = post;
            }
            this.remember_view(id);
            cx.notify();
        })
    };
    let bar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .px(px(6.))
        .child(chip(format!("t{id}:pre"), "Pre-request", !post, dot(has_pre), this).on_click(pick(false)))
        .child(chip(format!("t{id}:post"), "Post-response", post, dot(has_post), this).on_click(pick(true)))
        .child(div().flex_1())
        .child(div().pr(px(8.)).text_size(px(theme::TINY)).text_color(t.placeholder).child(match target {
            Target::Collection { .. } => "Runs for every request of the collection, before the folders' and the request's own.",
            Target::Folder { .. } => "Runs for every request in the folder, after the collection's.",
            _ => "Runs after the collection's and the folders' scripts. pm.*, console.log; ⌘/ comments a line.",
        }));
    let editor = code_edit::view(
        format!("t{id}:script-{post}"),
        move |this| this.tab_by_id(id).map(|tab| if tab.post_shown { &mut tab.post } else { &mut tab.pre }),
        Look {
            placeholder: if post { "pm.test(\"Status is 200\", () => pm.response.to.have.status(200));".into() } else { "pm.request.headers.add(\"X-Trace: \" + pm.variables.replaceIn(\"{{$guid}}\"));".into() },
            numbers: true,
            on_edit: Some(dirty(id)),
        },
        window,
        cx,
        this,
    );
    div().flex().flex_col().flex_1().min_h_0().gap(px(6.)).child(bar).child(div().flex().flex_col().flex_1().min_h_0().px(px(12.)).pb(px(10.)).child(boxed(editor, this)))
}
