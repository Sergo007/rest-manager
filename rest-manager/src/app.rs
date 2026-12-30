//! The window: its state, and the frame around the tabs (title bar, sidebar, tab bar, console,
//! status bar), laid out as Zed lays out its workspace.

use crate::code_edit::{self, CodeEdit, Syntax};
use crate::line_edit::LineEdit;
use crate::selectable;
use crate::store::{self, Past, SavedTab, SavedView, Settings};
use crate::tab::{Section, Tab, Target};
use crate::theme::{self, Theme};
use crate::ui::{self, Kind, Look, Tone};
use crate::widgets::{Dropdown, Input, Opt};
use gpui::{
    AnyElement, App, Context, Div, ExternalPaths, FocusHandle, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseMoveEvent,
    MouseUpEvent, SharedString, Stateful, Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px,
};
use postman_collection::{Collection, Environment};
use rest_engine::{Clients, Level, Log};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

actions!(
    rest_manager,
    [Quit, NewTab, CloseTab, NextTab, PreviousTab, SendRequest, SaveTab, CommandPalette, ToggleSidebar, CloseAllTabs, ToggleConsole, FocusUrl, Import, MigratePostman, SearchTabs, Reload]
);

/// Something a click does.
pub type Run = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

pub fn run(f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> Run {
    Rc::new(f)
}

/// A collection with the file it is kept in.
pub struct Coll {
    pub id: u64,
    pub path: PathBuf,
    pub data: Collection,
}

pub struct Env {
    pub id: u64,
    pub path: PathBuf,
    pub data: Environment,
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

pub struct Toast {
    pub id: u64,
    pub tone: Tone,
    pub text: SharedString,
}

pub struct Field {
    pub edit: LineEdit,
    pub focus: FocusHandle,
}

pub struct Palette {
    pub index: usize,
    /// It lists the open tabs, under the tab bar's end, instead of the commands.
    pub tabs: bool,
}

/// A row of the palette.
pub struct Entry {
    pub title: SharedString,
    pub group: SharedString,
    pub icon: &'static str,
    /// A request's method, written in place of the icon.
    pub method: Option<SharedString>,
    /// The tab has changes that are not saved.
    pub dirty: bool,
    pub run: Run,
}

/// A question over the window: a name to type, or something to confirm.
pub struct Prompt {
    pub title: SharedString,
    pub message: SharedString,
    /// The person types an answer (the field `prompt`).
    pub asks: bool,
    pub confirm: SharedString,
    pub danger: bool,
    /// Other answers than the main one: their buttons stand between Cancel and it.
    pub more: Vec<(SharedString, Run)>,
    pub on_ok: Rc<dyn Fn(&mut Workspace, String, &mut Window, &mut Context<Workspace>)>,
}

/// What the sidebar lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Collections,
    Environments,
    History,
}

/// An edge that is being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Sidebar,
    /// Between the request and its response.
    Split,
    Console,
}

pub struct Workspace {
    pub theme: Theme,
    pub settings: Settings,
    pub collections: Vec<Coll>,
    pub environments: Vec<Env>,
    pub globals: Environment,
    pub history: Vec<Past>,
    pub clients: Arc<Clients>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub tab_scroll: gpui::ScrollHandle,
    /// The tab the bar was last scrolled to: another one becoming active is brought into sight.
    pub tab_shown: Option<u64>,
    pub sidebar_open: bool,
    pub side: Side,
    /// The collections and folders whose content the tree shows, by id.
    pub expanded: HashSet<u64>,
    /// The section last looked at, and whether the post-response script was shown, by collection
    /// and item (0 for the collection itself).
    pub views: HashMap<(u64, u64), (Section, bool)>,
    /// The tree's rows as they are drawn; made again when `tree_stale`.
    pub tree: Vec<crate::sidebar::TreeRow>,
    pub tree_stale: bool,
    /// The tree's row the pointer is over: it shows its buttons.
    pub tree_hover: Option<usize>,
    pub tree_list: UniformListScrollHandle,
    pub tree_bar: crate::scrollbar::Scrollbar,
    pub console: CodeEdit,
    /// The console shows the headers and bodies of what is sent and what comes back.
    pub console_verbose: bool,
    pub drag: Option<Drag>,
    pub focus: FocusHandle,
    pub fields: HashMap<SharedString, Field>,
    pub dropdown: Option<Dropdown>,
    pub palette: Option<Palette>,
    pub prompt: Option<Prompt>,
    /// The open prompt's answer is shown as dots, and forgotten once given.
    pub prompt_secret: bool,
    pub migration: Option<crate::migration::Migration>,
    /// The cookies' dialog, when it is open.
    pub cookie_dialog: Option<crate::cookies::Dialog>,
    /// The jar's revision that `cookies.json` holds.
    pub cookies_saved: u64,
    /// The ticks of the clock so far: the files are looked at every fifth.
    ticks: u64,
    pub toasts: Vec<Toast>,
    pub next_id: u64,
    _subscriptions: Vec<Subscription>,
}

/// The colour a method is written in, as REST clients do.
pub fn method_colour(method: &str, t: &Theme) -> Hsla {
    match method {
        "GET" => t.success,
        "POST" => t.warning,
        "PUT" => t.accent,
        "PATCH" => gpui::rgb(if t.dark { 0xb477cf } else { 0xa449ab }).into(),
        "DELETE" => t.error,
        _ => t.muted,
    }
}

/// A method as the tree and the tabs abbreviate it.
pub fn method_short(method: &str) -> &str {
    match method {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        "PATCH" => "PATCH",
        other if other.len() > 5 => &other[..5],
        other => other,
    }
}

pub fn size_text(bytes: usize) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.),
        b => format!("{:.2} MB", b as f64 / 1024. / 1024.),
    }
}

pub fn time_text(time: Duration) -> String {
    match time.as_millis() {
        ms if ms < 1000 => format!("{ms} ms"),
        ms => format!("{:.2} s", ms as f64 / 1000.),
    }
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        let theme = Theme::of(settings.appearance, window.appearance());
        cx.set_global(Look(theme));
        let appearance = cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx));
        // Coming back from the program that wrote to the files, they are read at once.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload(false, window, cx);
            }
            cx.notify();
        });
        // The clock of what moves by itself: the console of a request that is out, its timer.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        selectable::set_focus(focus.clone());
        let tree_list = UniformListScrollHandle::new();
        let tree_bar = crate::scrollbar::Scrollbar::for_handle(tree_list.0.borrow().base_handle.clone());
        let mut this = Workspace {
            theme,
            collections: Vec::new(),
            environments: Vec::new(),
            globals: store::globals(),
            history: store::history(),
            clients: Arc::default(),
            tabs: Vec::new(),
            active: 0,
            tab_scroll: gpui::ScrollHandle::new(),
            tab_shown: None,
            sidebar_open: true,
            side: Side::Collections,
            expanded: HashSet::new(),
            views: HashMap::new(),
            tree: Vec::new(),
            tree_stale: true,
            tree_hover: None,
            tree_list,
            tree_bar,
            console: CodeEdit::viewer("", Syntax::Plain, cx.focus_handle()),
            console_verbose: false,
            drag: None,
            focus,
            fields: HashMap::new(),
            dropdown: None,
            palette: None,
            prompt: None,
            prompt_secret: false,
            migration: None,
            cookie_dialog: None,
            cookies_saved: 0,
            ticks: 0,
            toasts: Vec::new(),
            next_id: 0,
            settings,
            _subscriptions: vec![appearance, activation],
        };
        this.load_cookies();
        let (collections, mut failed) = store::collections();
        for (path, mut data) in collections {
            data.number(&mut this.next_id);
            let id = this.id();
            let file = file_name(&path);
            for entry in &this.settings.expanded {
                if *entry == file {
                    this.expanded.insert(id);
                } else if let Some(place) = entry.strip_prefix(&file).and_then(|rest| rest.strip_prefix("//")) {
                    // The folder at that place, if the file still has one there.
                    let mut items = Some(data.item.as_slice());
                    let mut found = None;
                    for index in place.split('/').map(str::parse::<usize>) {
                        found = index.ok().and_then(|index| items?.get(index)).filter(|item| item.item.is_some());
                        items = found.and_then(|item| item.item.as_deref());
                        if found.is_none() {
                            break;
                        }
                    }
                    if let Some(folder) = found {
                        this.expanded.insert(folder.uid);
                    }
                }
            }
            for view in this.settings.views.iter().filter(|view| view.file == file) {
                // The item at that place, if the file still has one there.
                let mut items = Some(data.item.as_slice());
                let mut uid = Some(0);
                for index in &view.place {
                    let found = items.and_then(|items| items.get(*index));
                    uid = found.map(|item| item.uid);
                    items = found.and_then(|item| item.item.as_deref());
                }
                if let (Some(uid), Some(section)) = (uid, Section::named(&view.section)) {
                    this.views.insert((id, uid), (section, view.post));
                }
            }
            this.collections.push(Coll { id, path, data });
        }
        let (environments, more) = store::environments();
        failed.extend(more);
        for (path, data) in environments {
            let id = this.id();
            this.environments.push(Env { id, path, data });
        }
        for error in failed {
            this.toast(Tone::Error, format!("Not read: {error}"), cx);
        }
        this.restore_tabs(window, cx);
        // A debug build sends the open request at once when asked to: a check of the whole path
        // (scripts, request, answer) that needs no hand on the mouse.
        if let (true, Ok(key)) = (cfg!(debug_assertions), std::env::var("REST_MANAGER_MIGRATE_ON_START")) {
            this.migrate_postman(key, cx);
        }
        if cfg!(debug_assertions) && std::env::var_os("REST_MANAGER_TABS_ON_START").is_some() {
            this.open_tab_list(window, cx);
        }
        if cfg!(debug_assertions) && std::env::var_os("REST_MANAGER_COOKIES_ON_START").is_some() {
            this.open_cookies(window, cx);
        }
        if cfg!(debug_assertions) && std::env::var_os("REST_MANAGER_SEND_ON_START").is_some() {
            this.send_active(cx);
        }
        // Files named on the command line are imported.
        let named: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|path| path.is_file()).collect();
        if !named.is_empty() {
            this.import_paths(named, cx);
        }
        this
    }

    pub fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = Theme::of(self.settings.appearance, window.appearance());
        cx.set_global(Look(self.theme));
        cx.notify();
    }

    pub fn cycle_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.appearance = self.settings.appearance.next();
        self.settings.save();
        self.apply_theme(window, cx);
    }

    /// Five times a second: what a request that is out told the console, and its timer.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What a server or a script did to the cookies goes to their file.
        self.save_cookies();
        // Every second: what another program wrote to the collections and environments is shown.
        self.ticks += 1;
        if self.ticks.is_multiple_of(5) {
            self.reload(false, window, cx);
        }
        if self.tabs.iter().any(|tab| tab.sending.is_some()) {
            self.drain_logs();
            cx.notify();
        }
        if self.migration.is_some() {
            self.drain_migration(cx);
            self.tree_stale = true;
            cx.notify();
        }
    }

    // What is open

    pub fn coll(&self, id: u64) -> Option<&Coll> {
        self.collections.iter().find(|c| c.id == id)
    }

    pub fn coll_mut(&mut self, id: u64) -> Option<&mut Coll> {
        self.collections.iter_mut().find(|c| c.id == id)
    }

    /// The environment in use.
    pub fn environment(&self) -> Option<&Env> {
        let file = &self.settings.environment;
        self.environments.iter().find(|e| !file.is_empty() && file_name(&e.path) == *file)
    }

    /// Writes a collection to its file.
    pub fn write_collection(&mut self, id: u64) -> Result<(), &'static str> {
        let Some(c) = self.coll(id) else { return Err("The collection is gone.") };
        store::write(&c.path, &c.data.to_json()).map_err(|_| "The collection's file could not be written.")
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn tab_by_id(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.active = index;
            self.dropdown = None;
            // The field of the tab that was shown does not keep the keyboard.
            window.focus(&self.focus, cx);
            self.save_tabs();
            cx.notify();
        }
    }

    /// Closes a tab; one with changes asks first.
    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else { return };
        if tab.dirty && tab.target != Target::Scratch {
            let (id, name) = (tab.id, self.tab_name(tab));
            self.ask(
                Prompt {
                    title: "Close without saving?".into(),
                    message: format!("{name} has changes that were not saved.").into(),
                    asks: false,
                    confirm: "Close".into(),
                    danger: true,
                    more: Vec::new(),
                    on_ok: Rc::new(move |this, _, window, cx| {
                        if let Some(index) = this.tabs.iter().position(|tab| tab.id == id) {
                            this.drop_tab(index, window, cx);
                        }
                    }),
                },
                window,
                cx,
            );
            return;
        }
        self.drop_tab(index, window, cx);
    }

    pub fn drop_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        let closed = self.tabs.remove(index);
        self.drop_fields(&format!("t{}:", closed.id));
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        window.focus(&self.focus, cx);
        self.save_tabs();
        cx.notify();
    }

    /// Closes every tab. Those with changes stay, and are asked about one after another.
    pub fn close_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        let shown = self.tab().map(|tab| tab.id);
        let (kept, closed): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs).into_iter().partition(Tab::unsaved);
        for tab in &closed {
            self.drop_fields(&format!("t{}:", tab.id));
        }
        self.tabs = kept;
        self.active = self.tabs.iter().position(|tab| Some(tab.id) == shown).unwrap_or(0);
        window.focus(&self.focus, cx);
        self.save_tabs();
        cx.notify();
        self.ask_to_save_next(window, cx);
    }

    /// Shows the first tab with changes and asks what to do with them; the answer goes on to the next.
    fn ask_to_save_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self.tabs.iter().filter(|tab| tab.unsaved()).count();
        let Some(index) = self.tabs.iter().position(Tab::unsaved) else { return };
        self.activate(index, window, cx);
        let (id, name) = (self.tabs[index].id, self.tab_name(&self.tabs[index]));
        let mut more: Vec<(SharedString, Run)> = vec![(
            "Don't save".into(),
            run(move |this, window, cx| {
                if let Some(index) = this.tabs.iter().position(|tab| tab.id == id) {
                    this.drop_tab(index, window, cx);
                }
                this.ask_to_save_next(window, cx);
            }),
        )];
        let mut message = format!("{name} has changes that were not saved.");
        if waiting > 1 {
            let rest = waiting - 1;
            message.push_str(&format!(" {rest} more {} with changes.", if rest == 1 { "tab is" } else { "tabs are" }));
            more.push((
                "Save all".into(),
                run(|this, window, cx| {
                    let ids: Vec<u64> = this.tabs.iter().filter(|tab| tab.unsaved()).map(|tab| tab.id).collect();
                    for id in ids {
                        this.save_and_close(id, window, cx);
                    }
                }),
            ));
        }
        self.ask(
            Prompt {
                title: "Save the changes?".into(),
                message: message.into(),
                asks: false,
                confirm: "Save".into(),
                danger: false,
                more,
                on_ok: Rc::new(move |this, _, window, cx| {
                    // A tab that could not be saved stays open, and the rest with it.
                    if this.save_and_close(id, window, cx) {
                        this.ask_to_save_next(window, cx);
                    }
                }),
            },
            window,
            cx,
        );
    }

    /// Saves a tab and closes it; one that could not be saved stays open.
    fn save_and_close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_tab(id, window, cx);
        match self.tabs.iter().position(|tab| tab.id == id) {
            Some(index) if self.tabs[index].dirty => false,
            Some(index) => {
                self.drop_tab(index, window, cx);
                true
            }
            None => true,
        }
    }

    /// Closes the tabs of what is no longer there: a deleted request, folder, collection.
    pub fn drop_tabs_where(&mut self, gone: impl Fn(Target) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(index) = self.tabs.iter().position(|tab| gone(tab.target)) {
            self.drop_tab(index, window, cx);
        }
    }

    /// The place of an item in its collection's tree: the index at every level.
    fn place_of(&self, coll: u64, uid: u64) -> Option<Vec<usize>> {
        fn walk(items: &[postman_collection::Item], uid: u64, trail: &mut Vec<usize>) -> bool {
            for (index, item) in items.iter().enumerate() {
                trail.push(index);
                if item.uid == uid || item.item.as_deref().is_some_and(|children| walk(children, uid, trail)) {
                    return true;
                }
                trail.pop();
            }
            false
        }
        let mut trail = Vec::new();
        walk(&self.coll(coll)?.data.item, uid, &mut trail).then_some(trail)
    }

    /// Remembers the open tabs and the open trees for the next run.
    pub fn save_tabs(&mut self) {
        let mut saved = Vec::new();
        let mut active = 0;
        for (index, tab) in self.tabs.iter().enumerate() {
            let entry = match tab.target {
                Target::Request { coll, item } | Target::Folder { coll, item } => self
                    .place_of(coll, item)
                    .zip(self.coll(coll))
                    .map(|(place, c)| SavedTab { file: file_name(&c.path), place }),
                Target::Collection { coll } => self.coll(coll).map(|c| SavedTab { file: file_name(&c.path), place: Vec::new() }),
                _ => None,
            };
            if let Some(entry) = entry {
                if index == self.active {
                    active = saved.len();
                }
                saved.push(entry);
            }
        }
        // A collection by its file's name, a folder by that and its place in the tree: `file//0/3`.
        fn folders(items: &[postman_collection::Item], open: &HashSet<u64>, trail: &mut Vec<usize>, file: &str, out: &mut Vec<String>) {
            for (index, item) in items.iter().enumerate() {
                let Some(children) = &item.item else { continue };
                trail.push(index);
                if open.contains(&item.uid) {
                    out.push(format!("{file}//{}", trail.iter().map(usize::to_string).collect::<Vec<_>>().join("/")));
                }
                folders(children, open, trail, file, out);
                trail.pop();
            }
        }
        let mut expanded: Vec<String> = Vec::new();
        for c in &self.collections {
            let file = file_name(&c.path);
            if self.expanded.contains(&c.id) {
                expanded.push(file.clone());
            }
            folders(&c.data.item, &self.expanded, &mut Vec::new(), &file, &mut expanded);
        }
        let mut views: Vec<SavedView> = self
            .views
            .iter()
            .filter_map(|(&(coll, item), &(section, post))| {
                let place = if item == 0 { Vec::new() } else { self.place_of(coll, item)? };
                Some(SavedView { file: file_name(&self.coll(coll)?.path), place, section: section.name().into(), post })
            })
            .collect();
        views.sort_by(|a, b| (&a.file, &a.place).cmp(&(&b.file, &b.place)));
        if self.settings.tabs != saved || self.settings.active != active || self.settings.expanded != expanded || self.settings.views != views {
            self.settings.tabs = saved;
            self.settings.views = views;
            self.settings.active = active;
            self.settings.expanded = expanded;
            self.settings.save();
        }
    }

    fn restore_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (saved, active) = (self.settings.tabs.clone(), self.settings.active);
        for entry in saved {
            let Some(c) = self.collections.iter().find(|c| file_name(&c.path) == entry.file) else { continue };
            let coll = c.id;
            let mut items = &c.data.item;
            let mut found = None;
            for index in &entry.place {
                let Some(item) = items.get(*index) else {
                    found = None;
                    break;
                };
                found = Some((item.uid, item.is_folder()));
                items = match &item.item {
                    Some(children) => children,
                    None => break,
                };
            }
            match (found, entry.place.is_empty()) {
                (Some((uid, false)), _) => self.open_request(coll, uid, window, cx),
                (Some((uid, true)), _) => self.open_settings(coll, uid, window, cx),
                (None, true) => self.open_settings(coll, 0, window, cx),
                _ => {}
            }
        }
        if active < self.tabs.len() {
            self.active = active;
        }
    }

    // Messages

    pub fn toast(&mut self, tone: Tone, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let id = self.id();
        self.toasts.push(Toast { id, tone, text: text.into() });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
        // Errors stay longer: they are read, and often copied.
        let seconds = if tone == Tone::Error { 14 } else { 4 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(seconds)).await;
            let _ = this.update(cx, |this, cx| {
                this.toasts.retain(|toast| toast.id != id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn copy(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.into()));
        self.toast(Tone::Success, "Copied", cx);
    }

    pub fn ask(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_with(prompt, "", window, cx);
    }

    /// Asks, with the answer's field filled in already (a name to change).
    pub fn ask_with(&mut self, prompt: Prompt, answer: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown = None;
        self.prompt_secret = false;
        self.set_text("prompt", answer, cx);
        if prompt.asks {
            self.focus_field("prompt", window, cx);
            if let Some(field) = self.fields.get_mut("prompt") {
                field.edit.select_all();
            }
        } else {
            window.focus(&self.focus, cx);
        }
        self.prompt = Some(prompt);
        cx.notify();
    }

    /// Asks for something that is not shown as it is typed.
    pub fn ask_secret(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_with(prompt, "", window, cx);
        self.prompt_secret = true;
    }

    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else { return };
        let typed = self.text("prompt");
        if prompt.asks && typed.is_empty() {
            self.prompt = Some(prompt);
            return;
        }
        window.focus(&self.focus, cx);
        if self.prompt_secret {
            // A key is not left in the field for the next prompt to find.
            self.set_text("prompt", "", cx);
            self.prompt_secret = false;
        }
        (prompt.on_ok)(self, typed, window, cx);
        cx.notify();
    }

    /// Escape closes the topmost thing that is open.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dropdown.is_some() {
            self.dropdown = None;
        } else if self.prompt.is_some() {
            self.prompt = None;
            if self.prompt_secret {
                self.set_text("prompt", "", cx);
                self.prompt_secret = false;
            }
        } else if let Some(dialog) = self.cookie_dialog.as_mut() {
            // First out of the cookie that is edited, then out of the dialog.
            if dialog.editing.take().is_none() {
                self.cookie_dialog = None;
            }
        } else {
            self.palette = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // The console

    pub fn console_line(&mut self, level: Level, text: &str) {
        let mark = match level {
            Level::Error => "error  ",
            Level::Warn => "warn   ",
            Level::Info => "info   ",
            Level::Log => "",
        };
        let stamp = chrono::Local::now().format("%H:%M:%S%.3f");
        // The lines after the first sit under it.
        let text = text.replace('\n', "\n              ");
        self.console.append(&format!("{stamp}  {mark}{text}"));
    }

    pub fn console_log(&mut self, log: Log) {
        match log {
            Log::Line { level, text } => self.console_line(level, &text),
            Log::Exchange { sent, result, from_script } => {
                let mut text = format!("{}{} {}", if from_script { "(script) " } else { "" }, sent.method, sent.url);
                if !sent.certificate.is_empty() {
                    text.push_str(&format!("  ·  client certificate {}", file_name(Path::new(&sent.certificate))));
                }
                let level = match &result {
                    Ok(response) => {
                        text.push_str(&format!(
                            "  →  {} {}  ·  {}  ·  {}",
                            response.code,
                            response.reason,
                            time_text(response.time),
                            size_text(response.body.len())
                        ));
                        if response.code >= 400 { Level::Warn } else { Level::Log }
                    }
                    Err(error) => {
                        text.push_str(&format!("  →  {error}"));
                        Level::Error
                    }
                };
                if self.console_verbose {
                    let cut = |body: &str| match body.char_indices().nth(4000) {
                        Some((at, _)) => format!("{}…", &body[..at]),
                        None => body.to_string(),
                    };
                    sent.headers.iter().for_each(|(key, value)| text.push_str(&format!("\n> {key}: {value}")));
                    if !sent.body.is_empty() {
                        text.push_str(&format!("\n> \n> {}", cut(&sent.body).replace('\n', "\n> ")));
                    }
                    if let Ok(response) = &result {
                        response.headers.iter().for_each(|(key, value)| text.push_str(&format!("\n< {key}: {value}")));
                        if !response.body.is_empty() && crate::json::is_text(&response.body) {
                            text.push_str(&format!("\n< \n< {}", cut(&response.text()).replace('\n', "\n< ")));
                        }
                    }
                }
                self.console_line(level, &text);
            }
        }
    }

    pub fn toggle_console(&mut self, cx: &mut Context<Self>) {
        self.settings.console_open = !self.settings.console_open;
        self.settings.save();
        cx.notify();
    }

    // Sizes

    /// The width of the page beside the sidebar.
    pub fn page_width(&self, window: &Window) -> f32 {
        let whole: f32 = window.viewport_size().width.into();
        (whole - if self.sidebar_open { self.settings.sidebar_width } else { 0. }).max(320.)
    }

    /// The height of the page between the tab bar and the console or the status bar.
    pub fn page_height(&self, window: &Window) -> f32 {
        let whole: f32 = window.viewport_size().height.into();
        let console = if self.settings.console_open { self.settings.console_height } else { 0. };
        (whole - theme::TITLEBAR - theme::TABBAR - theme::STATUSBAR - console).max(200.)
    }

    fn dragged(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        if !event.dragging() {
            self.drag = None;
            self.settings.save();
            return;
        }
        let (x, y): (f32, f32) = (event.position.x.into(), event.position.y.into());
        let whole: f32 = window.viewport_size().height.into();
        match drag {
            Drag::Sidebar => self.settings.sidebar_width = x.clamp(200., 640.),
            Drag::Console => self.settings.console_height = (whole - theme::STATUSBAR - y).clamp(80., whole - 260.),
            Drag::Split => {
                let top = theme::TITLEBAR + theme::TABBAR;
                self.settings.split = ((y - top) / self.page_height(window)).clamp(0.22, 0.85);
            }
        }
        cx.notify();
    }

    /// A thin edge that resizes what is beside it when dragged.
    pub fn handle(&self, drag: Drag, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let on = self.drag == Some(drag);
        let across = drag == Drag::Sidebar;
        div()
            .id(match drag {
                Drag::Sidebar => "drag-sidebar",
                Drag::Split => "drag-split",
                Drag::Console => "drag-console",
            })
            .flex_none()
            .when(across, |d| d.w(px(4.)).h_full().cursor_col_resize())
            .when(!across, |d| d.h(px(4.)).w_full().cursor_row_resize())
            .bg(if on { t.border_focused } else { t.border_variant.opacity(0.) })
            .hover(move |s| s.bg(t.border_focused.opacity(0.6)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.drag = Some(drag);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    // The palette

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_as(false, window, cx);
    }

    /// The open tabs, to find one among many by name.
    pub fn open_tab_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_as(true, window, cx);
    }

    fn open_palette_as(&mut self, tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dropdown = None;
        self.palette = Some(Palette { index: if tabs { self.active } else { 0 }, tabs });
        self.set_text("palette", "", cx);
        self.focus_field("palette", window, cx);
        cx.notify();
    }

    /// What the palette offers for the typed text: the commands, and every request by name.
    fn palette_commands(&self) -> Vec<Entry> {
        let query = self.text("palette").to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let matches = |title: &str, group: &str| {
            let (title, group) = (title.to_lowercase(), group.to_lowercase());
            words.iter().all(|word| title.contains(word) || group.contains(word))
        };
        let closing = |action: Run| {
            run(move |this, window, cx| {
                this.palette = None;
                window.focus(&this.focus, cx);
                action(this, window, cx);
            })
        };
        if self.palette.as_ref().is_some_and(|palette| palette.tabs) {
            return self
                .tabs
                .iter()
                .enumerate()
                .filter_map(|(_, tab)| {
                    let title = self.tab_name(tab);
                    let method = tab.target.is_request().then(|| tab.method.clone());
                    let (group, icon) = match tab.target {
                        Target::Request { coll, .. } => (self.coll(coll).map(|c| c.data.info.name.clone()).unwrap_or_default(), "route"),
                        Target::Folder { coll, .. } => (self.coll(coll).map(|c| c.data.info.name.clone()).unwrap_or_default(), "folder"),
                        Target::Collection { .. } => ("Collection".to_string(), "box"),
                        Target::Environment { .. } => ("Environment".to_string(), "globe"),
                        Target::Globals => (String::new(), "globe"),
                        Target::Certificates => ("Settings".to_string(), "lock"),
                        Target::Scratch => ("Not saved".to_string(), "route"),
                    };
                    let id = tab.id;
                    matches(&format!("{} {title}", method.as_deref().unwrap_or("")), &group).then(|| Entry {
                        title: title.into(),
                        group: group.into(),
                        icon,
                        method: method.map(|method| method_short(&method).to_string().into()),
                        dirty: tab.dirty,
                        // By its id: the list may be narrowed, and so its rows are not the tabs' places.
                        run: closing(run(move |this, window, cx| {
                            if let Some(index) = this.tabs.iter().position(|tab| tab.id == id) {
                                this.activate(index, window, cx);
                            }
                        })),
                    })
                })
                .collect();
        }
        let mut all: Vec<Entry> = Vec::new();
        let mut add = |title: &str, group: &str, icon: &'static str, action: Run| {
            if all.len() < 80 && matches(title, group) {
                all.push(Entry {
                    title: title.to_string().into(),
                    group: group.to_string().into(),
                    icon,
                    method: None,
                    dirty: false,
                    run: closing(action),
                });
            }
        };
        add("Search the open tabs", "View", "list", run(|this, window, cx| this.open_tab_list(window, cx)));
        add("Close all tabs", "View", "x", run(|this, window, cx| this.close_all_tabs(window, cx)));
        add("New request", "Request", "plus", run(|this, window, cx| this.new_request(None, window, cx)));
        add("Send the request", "Request", "send", run(|this, _, cx| this.send_active(cx)));
        add("Save", "Request", "save", run(|this, window, cx| this.save_active(window, cx)));
        add("Copy the request as curl", "Request", "terminal", run(|this, _, cx| {
            if let Some(command) = this.tab().map(|tab| tab.id).and_then(|id| this.curl_of(id)) {
                this.copy(command, cx);
            }
        }));
        add("Import Postman collections and environments…", "Files", "upload", run(|this, _, cx| this.import_dialog(cx)));
        add("Migrate everything from a Postman account…", "Files", "download", run(|this, window, cx| this.ask_postman_key(window, cx)));
        add("New collection", "Files", "box", run(|this, window, cx| this.ask_new_collection(window, cx)));
        add("New environment", "Files", "globe", run(|this, window, cx| this.ask_new_environment(window, cx)));
        add("Edit the global variables", "Files", "globe", run(|this, window, cx| this.open_environment(None, window, cx)));
        add("Client certificates by host…", "Sending", "lock", run(|this, window, cx| this.open_certificates(window, cx)));
        add("Reload the collections and environments from disk", "Files", "refresh", run(|this, window, cx| this.reload(true, window, cx)));
        add("Open the folder the collections are kept in", "Files", "folder-open", run(|_, _, cx| cx.open_with_system(&store::home())));
        add("Console: show or hide", "View", "terminal", run(|this, _, cx| this.toggle_console(cx)));
        add("Console: clear", "View", "trash", run(|this, _, cx| {
            this.console.set("");
            cx.notify();
        }));
        add("Sidebar: show or hide", "View", "sidebar", run(|this, _, cx| {
            this.sidebar_open = !this.sidebar_open;
            cx.notify();
        }));
        add("Switch theme", "View", "sun", run(|this, window, cx| this.cycle_appearance(window, cx)));
        add("Cookies…", "Sending", "list", run(|this, window, cx| this.open_cookies(window, cx)));
        add("Forget every cookie", "Sending", "trash", run(|this, _, cx| this.clear_cookies(cx)));
        add("Clear the history", "Sending", "history", run(|this, _, cx| {
            this.history.clear();
            store::save_history(&mut this.history);
            cx.notify();
        }));
        for env in &self.environments {
            let file = file_name(&env.path);
            add(&format!("Use environment: {}", env.data.name), "Environment", "globe", run(move |this, _, cx| this.use_environment(&file, cx)));
        }
        for c in &self.collections {
            let coll = c.id;
            for (folders, item) in c.data.requests() {
                let uid = item.uid;
                let method = item.request.as_ref().map_or("GET", |request| request.method.as_str());
                let mut group = c.data.info.name.clone();
                folders.iter().for_each(|folder| group.push_str(&format!(" / {folder}")));
                add(&format!("{method}  {}", item.name), &group, "route", run(move |this, window, cx| this.open_request(coll, uid, window, cx)));
            }
        }
        all
    }

    pub fn use_environment(&mut self, file: &str, cx: &mut Context<Self>) {
        self.settings.environment = file.to_string();
        self.settings.save();
        cx.notify();
    }

    pub fn send_active(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.tab().map(|tab| tab.id) {
            self.send(id, cx);
        }
    }

    pub fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tab().map(|tab| tab.id) {
            self.save_tab(id, window, cx);
        }
    }
}

// The frame

impl Workspace {
    fn title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut options = vec![Opt::new("", "No environment")];
        options.extend(self.environments.iter().map(|env| Opt::new(file_name(&env.path), env.data.name.clone())));
        let current = self.environment().map(|env| SharedString::from(env.data.name.clone()));
        let environment = self.select(
            "environment",
            current,
            "No environment",
            Some(210.),
            Rc::new(options),
            false,
            None,
            Rc::new(|this, option, _, cx| this.use_environment(&option.value, cx)),
            window,
            cx,
        );
        // macOS draws its traffic lights over the bar's left end.
        let lights = if cfg!(target_os = "macos") && !window.is_fullscreen() { 78. } else { 10. };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(theme::TITLEBAR))
            .pl(px(lights))
            .pr(px(10.))
            .bg(t.background)
            .border_b_1()
            .border_color(t.border)
            .text_size(px(theme::SMALL))
            .child(
                ui::icon_button("toggle-sidebar", "sidebar", "Toggle the sidebar", Tone::Neutral, &t).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    },
                )),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("REST Manager"))
            .child(div().flex_1())
            .child(
                div()
                    .id("open-palette")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(22.))
                    .px(px(8.))
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(t.border)
                    .text_color(t.placeholder)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.element_hover))
                    .child(ui::icon("search", 12., t.placeholder))
                    .child("Find a request or run a command…")
                    .child(ui::keys(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }, &t))
                    .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
            )
            .child(div().flex_1())
            .child(ui::icon("globe", 13., t.muted))
            .child(environment)
            .child(
                ui::icon_button("edit-environment", "pencil", "Edit the environment in use", Tone::Neutral, &t).on_click(
                    cx.listener(|this, _, window, cx| match this.environment().map(|env| env.id) {
                        Some(env) => this.open_environment(Some(env), window, cx),
                        None => {
                            this.side = Side::Environments;
                            this.sidebar_open = true;
                            cx.notify();
                        }
                    }),
                ),
            )
    }

    fn tab_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        // The tab that became active is brought into sight, however it became so.
        let active = self.tab().map(|tab| tab.id);
        if active != self.tab_shown {
            self.tab_shown = active;
            self.tab_scroll.scroll_to_item(self.active);
            // A tab that was just added has no place until a frame is drawn: asked again then.
            cx.on_next_frame(window, |this, _, cx| {
                this.tab_scroll.scroll_to_item(this.active);
                cx.notify();
            });
        }
        let mut bar = div().id("tabs").flex().flex_1().min_w_0().h_full().overflow_x_scroll().track_scroll(&self.tab_scroll);
        let tabs: Vec<(SharedString, Target, String, bool, bool)> = self
            .tabs
            .iter()
            .map(|tab| (self.tab_name(tab).into(), tab.target, tab.method.clone(), tab.dirty, tab.sending.is_some()))
            .collect();
        for (index, (title, target, method, dirty, sending)) in tabs.into_iter().enumerate() {
            let on = index == self.active;
            let group = SharedString::from(format!("tab-group-{index}"));
            let mark: AnyElement = if sending {
                ui::spinning("refresh", 12., t.accent, format!("tab-spin-{index}")).into_any_element()
            } else if target.is_request() {
                div()
                    .flex_none()
                    .font_family(theme::MONO)
                    .text_size(px(theme::TINY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(method_colour(&method, &t))
                    .child(SharedString::from(method_short(&method).to_string()))
                    .into_any_element()
            } else {
                let name = match target {
                    Target::Collection { .. } => "box",
                    Target::Folder { .. } => "folder",
                    Target::Certificates => "lock",
                    _ => "globe",
                };
                ui::icon(name, 13., if on { t.accent } else { t.muted }).into_any_element()
            };
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("tab-{index}")))
                    .group(group.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h_full()
                    .max_w(px(260.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .border_r_1()
                    .border_color(t.border_variant)
                    .text_size(px(theme::TEXT))
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.editor).text_color(t.text))
                    .when(!on, |d| d.border_b_1().text_color(t.muted).hover(move |s| s.text_color(t.text)))
                    .child(mark)
                    .child(div().min_w_0().truncate().when(target == Target::Scratch, |d| d.italic()).child(title))
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{index}")))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .rounded(px(theme::RADIUS))
                            .hover(move |s| s.bg(t.element_hover))
                            // A tab with changes shows a dot where its close button is.
                            .child(if dirty {
                                div().size(px(7.)).rounded_full().bg(t.warning).into_any_element()
                            } else {
                                div()
                                    .when(!on, |d| d.invisible().group_hover(group, |s| s.visible()))
                                    .child(ui::icon("x", 12., t.muted))
                                    .into_any_element()
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(index, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.activate(index, window, cx))),
            );
        }
        let listing = self.palette.as_ref().is_some_and(|palette| palette.tabs);
        let hint = if cfg!(target_os = "macos") { "Search the open tabs (⇧⌘A)" } else { "Search the open tabs (Ctrl+Shift+A)" };
        // The buttons stay at the bar's end however many tabs there are.
        div()
            .id("tab-bar")
            .flex()
            .flex_none()
            .h(px(theme::TABBAR))
            .bg(t.surface)
            .child(bar.child(div().flex_1().border_b_1().border_color(t.border_variant)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .px(px(6.))
                    .border_l_1()
                    .border_b_1()
                    .border_color(t.border_variant)
                    .child(
                        ui::icon_button("new-tab", "plus", "New request", Tone::Neutral, &t)
                            .on_click(cx.listener(|this, _, window, cx| this.new_request(None, window, cx))),
                    )
                    .child(
                        ui::icon_button("tab-list", "chevron-down", hint, if listing { Tone::Accent } else { Tone::Neutral }, &t).on_click(
                            cx.listener(|this, _, window, cx| {
                                if this.palette.as_ref().is_some_and(|palette| palette.tabs) {
                                    this.escape(window, cx);
                                } else {
                                    this.open_tab_list(window, cx);
                                }
                            }),
                        ),
                    ),
            )
    }

    fn status_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let small = move |id: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(5.))
                .h(px(20.))
                .rounded(px(theme::RADIUS))
                .cursor_pointer()
                .hover(move |s| s.bg(t.element_hover).text_color(t.text))
        };
        let sending = self.tabs.iter().filter(|tab| tab.sending.is_some()).count();
        let requests: usize = self.collections.iter().map(|c| c.data.requests().len()).sum();
        let (verify, follow, timeout) = (self.settings.verify_tls, self.settings.follow_redirects, self.settings.timeout);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(theme::STATUSBAR))
            .px(px(10.))
            .bg(t.background)
            .border_t_1()
            .border_color(t.border)
            .text_size(px(theme::TINY))
            .text_color(t.muted)
            .child(
                small("console")
                    .child(ui::icon("terminal", 12., if self.settings.console_open { t.accent } else { t.muted }))
                    .child("Console")
                    .tooltip(ui::tip("What was sent and what scripts logged"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_console(cx))),
            )
            .child(div().text_color(t.placeholder).child(format!(
                "{} {}, {} {}",
                self.collections.len(),
                if self.collections.len() == 1 { "collection" } else { "collections" },
                requests,
                if requests == 1 { "request" } else { "requests" }
            )))
            .when(sending > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(ui::spinning("refresh", 11., t.accent, "status-spin"))
                        .child(if sending == 1 { "Sending a request".to_string() } else { format!("Sending {sending} requests") }),
                )
            })
            .children(self.migration.as_ref().map(|migration| {
                small("migration")
                    .text_color(t.accent)
                    .child(ui::spinning("refresh", 11., t.accent, "migration-spin"))
                    .child(if migration.total == 0 {
                        format!("Migrating from {}: listing the account…", migration.source)
                    } else {
                        format!("Migrating from {}: {} of {}", migration.source, migration.done, migration.total)
                    })
                    .tooltip(ui::tip("Click to stop; what was brought is kept"))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_migration(cx)))
            }))
            .child(div().flex_1())
            .child(
                small("verify")
                    .child(ui::icon("lock", 12., if verify { t.muted } else { t.warning }))
                    .child(if verify { "TLS verified" } else { "TLS not verified" })
                    .when(!verify, |d| d.text_color(t.warning))
                    .tooltip(ui::tip("Verify TLS certificates: turn off to reach a server with a self-signed one"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.verify_tls = !this.settings.verify_tls;
                        this.settings.save();
                        cx.notify();
                    })),
            )
            .child(
                small("certificates")
                    .child(ui::icon("file-text", 12., t.muted))
                    .child(match self.settings.certificates.len() {
                        0 => "No client certificates".to_string(),
                        1 => "1 client certificate".to_string(),
                        n => format!("{n} client certificates"),
                    })
                    .tooltip(ui::tip("Client certificates by host. A collection, a folder or a request can name its own in its Certificate section"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_certificates(window, cx))),
            )
            .child(
                small("redirects")
                    .child(ui::icon("route", 12., t.muted))
                    .child(if follow { "Follows redirects" } else { "Redirects shown" })
                    .tooltip(ui::tip("Follow a 3xx answer to where it points, or show the 3xx answer itself"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.follow_redirects = !this.settings.follow_redirects;
                        this.settings.save();
                        cx.notify();
                    })),
            )
            .child(
                small("timeout")
                    .child(ui::icon("hourglass", 12., t.muted))
                    .child(if timeout == 0 { "No timeout".to_string() } else { format!("Timeout {timeout} s") })
                    .tooltip(ui::tip("How long a request may take before it is given up"))
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                        let options = [0, 5, 10, 30, 60, 120, 300]
                            .iter()
                            .map(|s| Opt::new(s.to_string(), if *s == 0 { "No timeout".to_string() } else { format!("{s} seconds") }))
                            .collect();
                        this.open_menu(
                            "timeout",
                            options,
                            200.,
                            event.position(),
                            Rc::new(|this, option, _, cx| match option.value.trim().parse::<u64>() {
                                Ok(seconds) if seconds <= 3600 => {
                                    this.settings.timeout = seconds;
                                    this.settings.save();
                                    cx.notify();
                                }
                                _ => this.toast(Tone::Warning, "Type a number of seconds, up to 3600; 0 for no timeout.", cx),
                            }),
                            window,
                            cx,
                        );
                    })),
            )
            .child(
                small("appearance")
                    .child(ui::icon(if t.dark { "moon" } else { "sun" }, 12., t.muted))
                    .child(self.settings.appearance.label())
                    .on_click(cx.listener(|this, _, window, cx| this.cycle_appearance(window, cx))),
            )
            .child(concat!("v", env!("CARGO_PKG_VERSION")))
    }

    fn console_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let verbose = self.console_verbose;
        let editor = code_edit::view("console", |this| Some(&mut this.console), code_edit::Look::default(), window, cx, self);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h(px(self.settings.console_height))
            .bg(t.editor)
            .border_t_1()
            .border_color(t.border)
            .child(self.handle(Drag::Console, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(10.))
                    .text_size(px(theme::SMALL))
                    .child(ui::icon("terminal", 13., t.muted))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Console"))
                    .child(div().flex_1())
                    .child(ui::checkbox("console-verbose", verbose, "Headers and bodies", &t).on_click(cx.listener(|this, _, _, cx| {
                        this.console_verbose = !this.console_verbose;
                        cx.notify();
                    })))
                    .child(ui::icon_button("console-copy", "copy", "Copy everything", Tone::Neutral, &t).on_click(cx.listener(
                        |this, _, _, cx| {
                            let text = this.console.text();
                            this.copy(text, cx);
                        },
                    )))
                    .child(ui::icon_button("console-clear", "trash", "Clear", Tone::Neutral, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.console.set("");
                        cx.notify();
                    })))
                    .child(
                        ui::icon_button("console-close", "x", "Hide the console", Tone::Neutral, &t)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_console(cx))),
                    ),
            )
            .child(editor)
    }

    fn palette_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (index, tabs) = self.palette.as_ref().map(|palette| (palette.index, palette.tabs))?;
        let t = self.theme;
        let commands = self.palette_commands();
        let index = index.min(commands.len().saturating_sub(1));
        let runs: Vec<Run> = commands.iter().map(|c| c.run.clone()).collect();
        let count = commands.len();
        let field = self.input(
            "palette",
            if tabs { "Search tabs" } else { "Find a request by name, or run a command" },
            Input {
                width: Some(if tabs { 330. } else { 580. }),
                bare: true,
                on_enter: Some(run(move |this, window, cx| {
                    if let Some(action) = runs.get(index) {
                        action(this, window, cx);
                    }
                })),
                on_edit: Some(run(|this, _, _| {
                    if let Some(palette) = this.palette.as_mut() {
                        palette.index = 0;
                    }
                })),
                on_arrow: Some(Rc::new(move |this, down, _, _| {
                    if let Some(palette) = this.palette.as_mut() {
                        palette.index =
                            if down { (palette.index + 1).min(count.saturating_sub(1)) } else { palette.index.saturating_sub(1) };
                    }
                })),
                ..Default::default()
            },
            window,
            cx,
        );
        let mut list = div().id("palette-list").flex().flex_col().max_h(px(400.)).overflow_y_scroll().py(px(4.));
        for (i, Entry { title, group, icon, method, dirty, run: action }) in commands.into_iter().enumerate() {
            let on = i == index;
            let mark: AnyElement = match method {
                Some(method) => div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(px(38.))
                    .font_family(theme::MONO)
                    .text_size(px(theme::TINY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(method_colour(&method, &t))
                    .child(method)
                    .into_any_element(),
                None if tabs => div().flex().flex_none().justify_end().w(px(38.)).child(ui::icon(icon, 14., t.muted)).into_any_element(),
                None => ui::icon(icon, 14., t.muted).into_any_element(),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("palette-{i}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .mx(px(4.))
                    .px(px(8.))
                    .rounded(px(theme::RADIUS))
                    .cursor_pointer()
                    .text_size(px(theme::TEXT))
                    .text_color(t.text)
                    .when(on, |d| d.bg(t.element_selected))
                    .hover(move |s| s.bg(t.element_hover))
                    .child(mark)
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(if tabs { 130. } else { 280. }))
                            .truncate()
                            .text_size(px(theme::TINY))
                            .text_color(t.placeholder)
                            .child(group),
                    )
                    .when(dirty, |d| d.child(div().flex_none().size(px(7.)).rounded_full().bg(t.warning)))
                    .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx))),
            );
        }
        if count == 0 {
            list = list.child(div().px(px(12.)).py(px(8.)).text_size(px(theme::SMALL)).text_color(t.placeholder).child("Nothing matches"));
        }
        Some(
            div()
                .id("palette-scrim")
                .absolute()
                .inset_0()
                .flex()
                .items_start()
                // The tabs' list hangs from the button that opens it, at the tab bar's end.
                .when(tabs, |d| d.justify_end().pt(px(theme::TITLEBAR + theme::TABBAR + 2.)).pr(px(8.)))
                .when(!tabs, |d| d.justify_center().pt(px(90.)))
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.palette = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .id("palette")
                        .flex()
                        .flex_col()
                        .w(px(if tabs { 400. } else { 640. }))
                        .h_auto()
                        .max_h(px(460.))
                        .rounded(px(theme::RADIUS_LARGE))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .h(px(38.))
                                .px(px(12.))
                                .border_b_1()
                                .border_color(t.border_variant)
                                .child(ui::icon("search", 14., t.placeholder))
                                .child(field),
                        )
                        .child(list)
                        .when(tabs && !self.tabs.is_empty(), |d| {
                            d.child(
                                div().flex().flex_none().justify_end().px(px(8.)).py(px(6.)).border_t_1().border_color(t.border_variant).child(
                                    ui::button("close-all-tabs", "Close all tabs", Kind::Ghost, &t)
                                        .on_click(cx.listener(|this, _, window, cx| this.close_all_tabs(window, cx))),
                                ),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    fn prompt_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.prompt.as_ref()?;
        let t = self.theme;
        let (title, message, asks, confirm, danger) =
            (prompt.title.clone(), prompt.message.clone(), prompt.asks, prompt.confirm.clone(), prompt.danger);
        let more: Vec<gpui::Stateful<Div>> = prompt
            .more
            .iter()
            .enumerate()
            .map(|(i, (label, action))| {
                let action = action.clone();
                ui::button(format!("prompt-more-{i}"), label.clone(), Kind::Default, &t).on_click(cx.listener(move |this, _, window, cx| {
                    this.prompt = None;
                    window.focus(&this.focus, cx);
                    action(this, window, cx);
                    cx.notify();
                }))
            })
            .collect();
        let field = asks.then(|| {
            self.input(
                "prompt",
                "",
                Input { width: Some(388.), mask: self.prompt_secret, on_enter: Some(run(|this, window, cx| this.answer(window, cx))), ..Default::default() },
                window,
                cx,
            )
        });
        Some(
            div()
                .id("prompt-scrim")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(120.))
                .bg(t.scrim)
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| this.escape(window, cx)))
                .child(
                    div()
                        .id("prompt")
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .w(px(420.))
                        .h_auto()
                        .p(px(16.))
                        .rounded(px(theme::RADIUS_LARGE))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(theme::HEADLINE)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .when(!message.is_empty(), |d| d.child(div().text_size(px(theme::SMALL)).text_color(t.muted).child(message)))
                        .children(field)
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .pt(px(4.))
                                .child(
                                    ui::button("prompt-cancel", "Cancel", Kind::Default, &t)
                                        .on_click(cx.listener(|this, _, window, cx| this.escape(window, cx))),
                                )
                                .children(more)
                                .child(
                                    ui::button("prompt-ok", confirm, if danger { Kind::Danger } else { Kind::Primary }, &t)
                                        .on_click(cx.listener(|this, _, window, cx| this.answer(window, cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn toasts(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.toasts.is_empty() {
            return None;
        }
        let t = self.theme;
        let mut column =
            div().absolute().right(px(14.)).bottom(px(theme::STATUSBAR + 12.)).flex().flex_col().gap(px(8.)).w(px(420.));
        for toast in &self.toasts {
            let (id, text) = (toast.id, toast.text.clone());
            let copy = text.clone();
            let icon = match toast.tone {
                Tone::Error | Tone::Warning => "alert",
                Tone::Success => "check",
                _ => "info",
            };
            column = column.child(
                div()
                    .id(SharedString::from(format!("toast-{id}")))
                    .occlude()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(theme::RADIUS_LARGE))
                    .bg(t.surface)
                    .border_1()
                    .border_color(toast.tone.text(&t).opacity(0.5))
                    .shadow_lg()
                    .text_size(px(theme::SMALL))
                    .text_color(t.text)
                    .child(div().pt(px(1.)).child(ui::icon(icon, 14., toast.tone.text(&t))))
                    .child(div().flex_1().min_w_0().child(selectable::selectable(format!("toast-{id}"), text, t.selection)))
                    .when(toast.tone == Tone::Error, |d| {
                        d.child(
                            ui::icon_button(SharedString::from(format!("toast-copy-{id}")), "copy", "Copy the message", Tone::Neutral, &t)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.to_string()));
                                })),
                        )
                    })
                    .child(
                        ui::icon_button(SharedString::from(format!("toast-x-{id}")), "x", "Dismiss", Tone::Neutral, &t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toasts.retain(|toast| toast.id != id);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        Some(column)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let page = crate::request::page(self, window, cx);
        let console = self.settings.console_open.then(|| self.console_panel(window, cx));
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.tab_bar(window, cx))
            .child(div().flex().flex_col().flex_1().min_h_0().bg(t.editor).child(page))
            .children(console);
        let title_bar = self.title_bar(window, cx);
        let sidebar = self.sidebar_open.then(|| crate::sidebar::render(self, window, cx));
        let edge = self.sidebar_open.then(|| self.handle(Drag::Sidebar, cx));
        let status_bar = self.status_bar(cx);
        let palette = self.palette_overlay(window, cx);
        let cookies = crate::cookies::overlay(self, window, cx);
        let prompt = self.prompt_overlay(window, cx);
        let menu = self.floating_menu(window, cx);
        let toasts = self.toasts(cx);
        div()
            .id("root")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.background)
            .text_color(t.text)
            .font_family(theme::FONT)
            .text_size(px(theme::TEXT))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if this.palette.is_some() || this.dropdown.is_some() || this.prompt.is_some() || this.cookie_dialog.is_some() {
                    this.escape(window, cx);
                } else if this.tabs.is_empty() {
                    window.remove_window();
                } else {
                    this.close_tab(this.active, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseAllTabs, window, cx| {
                if this.prompt.is_none() {
                    this.close_all_tabs(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_request(None, window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                if !this.tabs.is_empty() {
                    this.activate((this.active + 1) % this.tabs.len(), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                if !this.tabs.is_empty() {
                    this.activate((this.active + this.tabs.len() - 1) % this.tabs.len(), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SendRequest, _, cx| this.send_active(cx)))
            .on_action(cx.listener(|this, _: &SaveTab, window, cx| this.save_active(window, cx)))
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| this.open_palette(window, cx)))
            .on_action(cx.listener(|this, _: &SearchTabs, window, cx| this.open_tab_list(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleConsole, _, cx| this.toggle_console(cx)))
            .on_action(cx.listener(|this, _: &Import, _, cx| this.import_dialog(cx)))
            .on_action(cx.listener(|this, _: &Reload, window, cx| this.reload(true, window, cx)))
            .on_action(cx.listener(|this, _: &MigratePostman, window, cx| this.ask_postman_key(window, cx)))
            .on_action(cx.listener(|this, _: &FocusUrl, window, cx| {
                if let Some(key) = this.tab().filter(|tab| tab.target.is_request()).map(|tab| tab.key("url")) {
                    this.focus_field(&key, window, cx);
                    if let Some(field) = this.fields.get_mut(key.as_str()) {
                        field.edit.select_all();
                    }
                    cx.notify();
                }
            }))
            // A press anywhere drops the selected text; a press in text then starts a new one.
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if selectable::clear() {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| this.dragged(event, window, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.drag.take().is_some() {
                        this.settings.save();
                        cx.notify();
                    }
                }),
            )
            // Files dropped on the window are imported.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.import_paths(paths.paths().to_vec(), cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "c" if event.keystroke.modifiers.secondary(cx) => {
                    if let Some(text) = selectable::selected() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    }
                }
                "escape" => {
                    if selectable::clear() {
                        cx.notify();
                    }
                    this.escape(window, cx)
                }
                "enter" if this.prompt.as_ref().is_some_and(|prompt| !prompt.asks) => this.answer(window, cx),
                "tab" => {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.notify();
                }
                _ => {}
            }))
            .child(title_bar)
            .child(div().flex().flex_1().min_h_0().children(sidebar).children(edge).child(body))
            .child(status_bar)
            .children(palette)
            .children(cookies)
            .children(prompt)
            .children(menu)
            .children(toasts)
    }
}

/// Quits when the last window closes, and binds the keys.
pub fn init(cx: &mut App) {
    use gpui::KeyBinding;
    // Cmd on macOS, Ctrl elsewhere.
    let mac = cfg!(target_os = "macos");
    // The bindings live as long as the app does: so do their names.
    let key = |keys: &str| -> &'static str { Box::leak(format!("{}-{keys}", if mac { "cmd" } else { "ctrl" }).into_boxed_str()) };
    let mut keys = vec![
        KeyBinding::new(key("w"), CloseTab, None),
        KeyBinding::new(key("alt-w"), CloseAllTabs, None),
        KeyBinding::new(key("t"), NewTab, None),
        KeyBinding::new(key("n"), NewTab, None),
        KeyBinding::new(key("enter"), SendRequest, None),
        KeyBinding::new(key("s"), SaveTab, None),
        KeyBinding::new(key("l"), FocusUrl, None),
        KeyBinding::new(key("k"), CommandPalette, None),
        KeyBinding::new(key("p"), CommandPalette, None),
        KeyBinding::new(key("shift-p"), CommandPalette, None),
        KeyBinding::new(key("shift-a"), SearchTabs, None),
        KeyBinding::new(key("b"), ToggleSidebar, None),
        KeyBinding::new(key("j"), ToggleConsole, None),
        KeyBinding::new(key("o"), Import, None),
        KeyBinding::new(key("r"), Reload, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
    ];
    if mac {
        keys.push(KeyBinding::new("cmd-q", Quit, None));
        keys.push(KeyBinding::new("cmd-}", NextTab, None));
        keys.push(KeyBinding::new("cmd-{", PreviousTab, None));
    }
    cx.bind_keys(keys);
    cx.on_action(|_: &Quit, cx| cx.quit());
}
