//! The parts that hold state in the window: text fields and selects.

use crate::app::{Field, Run, Workspace, run};
use crate::line_edit::{self, Key, LineEdit, Open};
use crate::theme;
use crate::ui;
use gpui::{
    AnyElement, ClickEvent, Context, Div, KeyDownEvent, Pixels, Point, ScrollEvent, SharedString, Stateful, Window, anchored, deferred, div,
    prelude::*, px,
};
use std::rc::Rc;

// Text fields

/// The longest text a field takes unless told otherwise: a token or a signed URL fits.
const LONGEST: usize = 100_000;

/// How a text field is drawn and what its keys do.
#[derive(Clone, Default)]
pub struct Input {
    /// The box's width; `None` fills the row.
    pub width: Option<f32>,
    pub mono: bool,
    /// Shown, selectable by nothing, never edited.
    pub readonly: bool,
    /// Shown as dots: a key, a password.
    pub mask: bool,
    /// No box: the field sits inside something that draws one (the palette, a select's filter).
    pub bare: bool,
    pub icon: Option<&'static str>,
    /// The longest text it takes; 100 000 when 0.
    pub max: usize,
    pub on_enter: Option<Run>,
    pub on_edit: Option<Run>,
    /// Up (`false`) and Down (`true`), for a field that drives a list.
    pub on_arrow: Option<Rc<dyn Fn(&mut Workspace, bool, &mut Window, &mut Context<Workspace>)>>,
    /// A cell of a table (a `bare` field in a row, 8 px from the cell's sides). Without the focus
    /// it shows its text from the start, cut with … at the cell's end; with it, it opens over the
    /// rows below and shows all of its text, wrapped.
    pub opens: bool,
    /// A field that `opens` draws what is not seen: a space as ·, a tab as →, a line end as ↵.
    pub marks: bool,
    /// A field that `opens` takes line ends: Shift-Enter makes one, a paste keeps its lines.
    pub lines: bool,
}

/// Finds the text of a field that was drawn, for what the mouse does in it.
fn edit_of(key: SharedString) -> impl Fn(&mut Workspace) -> &mut LineEdit + Clone + 'static {
    move |this| &mut this.fields.get_mut(&key).expect("a drawn field exists").edit
}

impl Workspace {
    fn ensure_field(&mut self, key: &SharedString, max: usize, cx: &mut Context<Self>) {
        if !self.fields.contains_key(key) {
            let max = if max == 0 { LONGEST } else { max };
            self.fields.insert(
                key.clone(),
                Field { edit: LineEdit::new(String::new(), max, 40), focus: cx.focus_handle().tab_index(0).tab_stop(true) },
            );
        }
    }

    /// The field's text as it is typed, spaces at its ends included.
    pub fn raw_text(&self, key: &str) -> String {
        self.fields.get(key).map(|f| f.edit.text().to_string()).unwrap_or_default()
    }

    /// Forgets the fields whose keys start with `prefix`: those of a tab that closed.
    pub fn drop_fields(&mut self, prefix: &str) {
        self.fields.retain(|key, _| !key.starts_with(prefix));
    }

    /// The field's text, trimmed. Empty when the field was never shown.
    pub fn text(&self, key: &str) -> String {
        self.fields.get(key).map(|f| f.edit.text().trim().to_string()).unwrap_or_default()
    }

    pub fn set_text(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        self.set_text_max(key, value, 0, cx);
    }

    /// Sets the text of a field that takes more than a line's worth (JSON).
    pub fn set_text_max(&mut self, key: &str, value: &str, max: usize, cx: &mut Context<Self>) {
        let key = SharedString::from(key.to_string());
        let max = if max == 0 { LONGEST } else { max };
        self.ensure_field(&key, max.max(value.chars().count()), cx);
        if let Some(field) = self.fields.get_mut(&key) {
            field.edit.set(value.to_string());
            // Shown from its start: an address is read from its scheme, not from its tail.
            field.edit.place(0);
        }
    }

    pub fn focus_field(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let key = SharedString::from(key.to_string());
        self.ensure_field(&key, 0, cx);
        if let Some(field) = self.fields.get(&key) {
            window.focus(&field.focus, cx);
        }
    }

    /// A one-line text field bound to `key`: read it with [`Workspace::text`].
    pub fn input(
        &mut self,
        key: &str,
        placeholder: &str,
        o: Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let key = SharedString::from(key.to_string());
        self.ensure_field(&key, o.max, cx);
        let field = self.fields.get_mut(&key).expect("the field was just ensured");
        let focused = field.focus.is_focused(window) && !o.readonly;
        // How many characters fit: the box's inner width over the average advance of the font.
        let inner = o.width.unwrap_or(260.) - if o.bare { 0. } else { 18. } - if o.icon.is_some() { 20. } else { 0. };
        field.edit.show((inner / if o.mono { 7.9 } else { 6.9 }).max(4.) as usize);
        let opens = o.opens && !o.readonly;
        field.edit.lines(opens && o.lines);
        let placeholder = SharedString::from(placeholder.to_string());
        let mut open = None;
        let content = if opens && focused {
            let font = gpui::font(if o.mono { theme::MONO } else { theme::FONT });
            let look = Open { font, size: px(if o.mono { theme::SMALL } else { theme::TEXT }), width: px(inner), marks: o.marks };
            open = Some(line_edit::opened(&mut field.edit, &t, look, placeholder, window));
            div()
        } else if opens {
            line_edit::closed(&mut field.edit, &t, o.marks, placeholder)
        } else {
            line_edit::content(&field.edit, &t, focused, o.mask, placeholder)
        };
        let handle = field.focus.clone();
        let base = div()
            .id(gpui::ElementId::Name(format!("input-{key}").into()))
            .track_focus(&handle)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(theme::CONTROL))
            .overflow_hidden()
            .text_size(px(theme::TEXT))
            .when(o.mono, |d| d.font_family(theme::MONO).text_size(px(theme::SMALL)))
            .when_some(o.width, |d, w| d.flex_none().w(px(w)))
            .when(o.width.is_none(), |d| d.flex_1().min_w(px(80.)))
            .when(!o.bare, |d| {
                d.px(px(8.))
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(if focused { t.border_focused } else { t.border })
                    .bg(if o.readonly { t.surface } else { t.editor })
            })
            .when(o.readonly, |d| d.opacity(0.75))
            .when(!o.readonly, |d| d.cursor_text())
            .when_some(o.icon, |d, name| d.child(ui::icon(name, 13., t.placeholder)))
            .child(div().flex_1().min_w_0().overflow_hidden().child(content));
        if o.readonly {
            return base;
        }
        let focus_key = key.clone();
        let base = base
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(field) = this.fields.get(&focus_key) {
                    window.focus(&field.focus, cx);
                }
                cx.notify();
            }))
            .on_key_down(cx.listener({
                let key = key.clone();
                move |this, event: &KeyDownEvent, window, cx| {
                    let name = event.keystroke.key.as_str();
                    if let (Some(arrow), true) = (&o.on_arrow, name == "up" || name == "down") {
                        arrow(this, name == "down", window, cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    let Some(field) = this.fields.get_mut(&key) else { return };
                    // The lines of an open field are the window's to measure: the field's own keys know no window.
                    let mods = event.keystroke.modifiers;
                    if (name == "up" || name == "down") && !mods.platform && !mods.control && !mods.alt {
                        if field.edit.line_move(name == "down", mods.shift, window) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                        return;
                    }
                    match line_edit::handle(&mut field.edit, event, cx) {
                        // Tab, shortcuts: the window's.
                        Key::Pass => return,
                        Key::Enter => {
                            if let Some(enter) = &o.on_enter {
                                enter(this, window, cx);
                            }
                        }
                        Key::Escape => this.escape(window, cx),
                        Key::Edited => {
                            if let Some(edit) = &o.on_edit {
                                edit(this, window, cx);
                            }
                        }
                        _ => {}
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        let edit = edit_of(key);
        let base = line_edit::mouse(base, cx, edit.clone());
        let Some(lines) = open else { return base };
        // The open field: a box over the cell and the rows below it, its first line where the cell's one was.
        let wheel = edit.clone();
        let over = div()
            .occlude()
            .w(px(inner + 16.))
            .px(px(7.))
            .py(px((theme::ROW - line_edit::LINE) / 2. - 1.))
            .rounded(px(theme::RADIUS))
            .border_1()
            .border_color(t.border_focused)
            .bg(t.editor)
            .shadow_lg()
            .overflow_hidden()
            .cursor_text()
            .child(lines)
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if wheel(this).wheel(event.delta.pixel_delta(px(line_edit::LINE)).y.into()) {
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            // A press anywhere else closes it; a press on another field then gives that one the focus.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        let over = line_edit::mouse(over, cx, edit);
        base.child(
            div()
                .absolute()
                .left(px(-8.))
                .top(px((theme::CONTROL - theme::ROW) / 2.))
                .child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(over)).with_priority(1)),
        )
    }
}

// Selects

#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub value: SharedString,
    pub label: SharedString,
}

impl Opt {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Opt { value: value.into(), label: label.into() }
    }

    /// An option shown as its value.
    pub fn plain(value: &str) -> Self {
        Opt { value: value.to_string().into(), label: value.to_string().into() }
    }
}

#[allow(dead_code)]
pub fn opts(values: &[&str]) -> Rc<Vec<Opt>> {
    Rc::new(values.iter().map(|v| Opt::plain(v)).collect())
}

pub type Pick = Rc<dyn Fn(&mut Workspace, &Opt, &mut Window, &mut Context<Workspace>)>;

/// The one open list of options.
pub struct Dropdown {
    /// The select it belongs to.
    pub owner: SharedString,
    pub options: Rc<Vec<Opt>>,
    pub index: usize,
    pub width: f32,
    /// Its options are being fetched.
    pub loading: bool,
    /// Enter takes what is typed when no option matches it (a project id, a duration).
    pub free: bool,
    /// Where a list that belongs to no select opens: at the click that asked for it.
    pub at: Option<Point<Pixels>>,
    pub on_pick: Pick,
}

impl Workspace {
    /// The options the open list shows for what is typed in its filter.
    fn dropdown_matches(&self) -> Vec<Opt> {
        let Some(dropdown) = &self.dropdown else { return Vec::new() };
        let query = self.text("dropdown-filter").to_lowercase();
        dropdown
            .options
            .iter()
            .filter(|o| query.is_empty() || o.label.to_lowercase().contains(&query) || o.value.to_lowercase().contains(&query))
            // A long list is narrowed by typing, not by scrolling through all of it.
            .take(300)
            .cloned()
            .collect()
    }

    pub fn open_dropdown(
        &mut self,
        owner: SharedString,
        options: Rc<Vec<Opt>>,
        width: f32,
        free: bool,
        on_pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_text("dropdown-filter", "", cx);
        self.dropdown = Some(Dropdown { owner, options, index: 0, width, loading: false, free, at: None, on_pick });
        self.focus_field("dropdown-filter", window, cx);
        cx.notify();
    }

    /// Opens a list of options at a point of the window, for a button that is not a select.
    pub fn open_menu(
        &mut self,
        owner: &str,
        options: Vec<Opt>,
        width: f32,
        at: Point<Pixels>,
        on_pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dropdown(owner.to_string().into(), Rc::new(options), width, true, on_pick, window, cx);
        if let Some(dropdown) = self.dropdown.as_mut() {
            dropdown.at = Some(at);
        }
    }

    /// The list opened by `open_menu`, drawn over the window.
    pub fn floating_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.dropdown.as_ref()?.at?;
        let menu = self.dropdown_menu(window, cx);
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2).into_any_element())
    }

    /// A select: shows `current` and opens the list of `options` under itself.
    pub fn select(
        &mut self,
        key: &str,
        current: Option<SharedString>,
        placeholder: &str,
        width: Option<f32>,
        options: Rc<Vec<Opt>>,
        free: bool,
        on_open: Option<Run>,
        on_pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let key = SharedString::from(key.to_string());
        let open = self.dropdown.as_ref().is_some_and(|d| d.owner == key);
        let menu_width = width.unwrap_or(300.).max(200.);
        let label = current.clone().unwrap_or_else(|| placeholder.to_string().into());
        let mut root = div()
            .relative()
            .when_some(width, |d, w| d.flex_none().w(px(w)))
            .when(width.is_none(), |d| d.flex_1().min_w(px(80.)))
            .child(
                div()
                    .id(gpui::ElementId::Name(format!("select-{key}").into()))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(theme::CONTROL))
                    .px(px(8.))
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(if open { t.border_focused } else { t.border })
                    .bg(t.element)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.element_hover))
                    .text_size(px(theme::TEXT))
                    .text_color(if current.is_some() { t.text } else { t.placeholder })
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(ui::icon("chevron-down", 12., t.muted))
                    .on_click(cx.listener({
                        let (key, options, on_pick) = (key.clone(), options.clone(), on_pick.clone());
                        move |this, _, window, cx| {
                            if this.dropdown.as_ref().is_some_and(|d| d.owner == key) {
                                this.dropdown = None;
                                cx.notify();
                                return;
                            }
                            this.open_dropdown(key.clone(), options.clone(), menu_width, free, on_pick.clone(), window, cx);
                            if let Some(on_open) = &on_open {
                                on_open(this, window, cx);
                            }
                        }
                    })),
            );
        if open {
            let menu = self.dropdown_menu(window, cx);
            root = root.child(
                div().absolute().left_0().top(px(theme::CONTROL + 2.)).child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2)),
            );
        }
        root
    }

    fn dropdown_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let matches = self.dropdown_matches();
        let Some(dropdown) = &self.dropdown else { return div().into_any_element() };
        let (width, loading, free, total) = (dropdown.width, dropdown.loading, dropdown.free, dropdown.options.len());
        let typed = self.text("dropdown-filter");
        let index = dropdown.index.min(matches.len().saturating_sub(1));
        let count = matches.len();
        let picked = matches.get(index).cloned();
        let filter = self.input(
            "dropdown-filter",
            "Filter",
            Input {
                width: Some(width - 40.),
                bare: true,
                on_enter: Some(run(move |this, window, cx| {
                    let typed = this.text("dropdown-filter");
                    let free = this.dropdown.as_ref().is_some_and(|d| d.free) && !typed.is_empty();
                    let option = picked.clone().or_else(|| free.then(|| Opt::plain(&typed)));
                    if let (Some(option), Some(dropdown)) = (option, this.dropdown.take()) {
                        (dropdown.on_pick)(this, &option, window, cx);
                    }
                })),
                on_edit: Some(run(|this, _, _| {
                    if let Some(dropdown) = this.dropdown.as_mut() {
                        dropdown.index = 0;
                    }
                })),
                on_arrow: Some(Rc::new(move |this, down, _, _| {
                    if let Some(dropdown) = this.dropdown.as_mut() {
                        dropdown.index =
                            if down { (dropdown.index + 1).min(count.saturating_sub(1)) } else { dropdown.index.saturating_sub(1) };
                    }
                })),
                ..Default::default()
            },
            window,
            cx,
        );
        let mut list = div().id("dropdown-list").flex().flex_col().max_h(px(360.)).overflow_y_scroll().py(px(4.));
        for (i, option) in matches.into_iter().enumerate() {
            list = list.child(
                div()
                    .id(gpui::ElementId::NamedInteger("dropdown-option".into(), i as u64))
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(24.))
                    .mx(px(4.))
                    .px(px(8.))
                    .rounded(px(theme::RADIUS))
                    .cursor_pointer()
                    .text_size(px(theme::TEXT))
                    .text_color(t.text)
                    .when(i == index, |d| d.bg(t.element_selected))
                    .hover(move |s| s.bg(t.element_hover))
                    .child(div().truncate().child(option.label.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(dropdown) = this.dropdown.take() {
                            (dropdown.on_pick)(this, &option, window, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        if count == 0 {
            list = list.child(div().px(px(12.)).py(px(6.)).text_size(px(theme::SMALL)).text_color(t.placeholder).child(
                if loading {
                    "Loading…"
                } else if free && !typed.is_empty() {
                    "Press Enter to use what you typed"
                } else if total == 0 {
                    "No options"
                } else {
                    "Nothing matches"
                },
            ));
        }
        div()
            .id("dropdown-menu")
            .occlude()
            .flex()
            .flex_col()
            .w(px(width))
            .rounded(px(theme::RADIUS))
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .font_family(theme::FONT)
            // The filter is always focused, so typing narrows any list; it is drawn only for a long one.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .border_b_1()
                    .border_color(t.border_variant)
                    .child(ui::icon("search", 12., t.placeholder))
                    .child(filter),
            )
            .child(list)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.dropdown = None;
                cx.notify();
            }))
            .into_any_element()
    }
}
