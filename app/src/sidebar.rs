//! The sidebar: the collections as a tree, the environments, the history; and what is done to
//! them from there (import, export, add, rename, duplicate, delete).

use crate::app::{Coll, Env, Prompt, Side, Workspace, file_name, method_colour, method_short, run};
use crate::store;
use crate::tab::Target;
use crate::theme;
use crate::ui::{self, Tone};
use crate::widgets::{Input, Opt};
use gpui::{AnyElement, Context, Div, FontWeight, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Window, div, prelude::*, px, uniform_list};
use postman_collection::{Collection, File, Item, Request};
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Collection,
    Folder,
    Request,
}

/// A row of the tree as it is drawn.
#[derive(Clone)]
pub struct TreeRow {
    pub depth: usize,
    pub coll: u64,
    /// The item; 0 for the collection's own row.
    pub uid: u64,
    pub kind: Kind,
    pub name: SharedString,
    pub method: SharedString,
    pub open: bool,
}

/// Gives a copied item, and everything in it, ids of its own.
fn renumber(item: &mut Item, next: &mut u64) {
    *next += 1;
    item.uid = *next;
    item.item.iter_mut().flatten().for_each(|child| renumber(child, next));
}

impl Workspace {
    /// Makes the rows the tree shows: the open collections and folders, or with a filter typed
    /// everything that matches it and what holds it. With the filter set to the collections'
    /// names, it only picks the collections, which stay open or closed as they were.
    pub fn rebuild_tree(&mut self) {
        fn walk(items: &[Item], coll: u64, depth: usize, filter: &str, expanded: &std::collections::HashSet<u64>, out: &mut Vec<TreeRow>) -> bool {
            let mut any = false;
            for item in items {
                let named = filter.is_empty() || item.name.to_lowercase().contains(filter);
                match &item.item {
                    Some(children) => {
                        let open = !filter.is_empty() || expanded.contains(&item.uid);
                        let at = out.len();
                        out.push(TreeRow {
                            depth,
                            coll,
                            uid: item.uid,
                            kind: Kind::Folder,
                            name: item.name.clone().into(),
                            method: "".into(),
                            open,
                        });
                        // A folder whose name matches shows everything in it.
                        let inner = open && walk(children, coll, depth + 1, if named { "" } else { filter }, expanded, out);
                        if filter.is_empty() || named || inner {
                            any = true;
                        } else {
                            out.truncate(at);
                        }
                    }
                    None => {
                        let request = item.request.as_ref();
                        if named || request.is_some_and(|request| request.url.raw.to_lowercase().contains(filter)) {
                            any = true;
                            out.push(TreeRow {
                                depth,
                                coll,
                                uid: item.uid,
                                kind: Kind::Request,
                                name: item.name.clone().into(),
                                method: request.map_or("GET", |request| request.method.as_str()).to_uppercase().into(),
                                open: false,
                            });
                        }
                    }
                }
            }
            any
        }
        let filter = self.text("tree-filter").to_lowercase();
        let only_collections = self.settings.filter_collections;
        let mut rows = Vec::new();
        for c in &self.collections {
            let named = c.data.info.name.to_lowercase().contains(&filter);
            if only_collections {
                if !named {
                    continue;
                }
                let open = self.expanded.contains(&c.id);
                rows.push(TreeRow {
                    depth: 0,
                    coll: c.id,
                    uid: 0,
                    kind: Kind::Collection,
                    name: c.data.info.name.clone().into(),
                    method: "".into(),
                    open,
                });
                if open {
                    walk(&c.data.item, c.id, 1, "", &self.expanded, &mut rows);
                }
                continue;
            }
            let open = !filter.is_empty() || self.expanded.contains(&c.id);
            let at = rows.len();
            rows.push(TreeRow {
                depth: 0,
                coll: c.id,
                uid: 0,
                kind: Kind::Collection,
                name: c.data.info.name.clone().into(),
                method: "".into(),
                open,
            });
            let inner = open && walk(&c.data.item, c.id, 1, if named { "" } else { &filter }, &self.expanded, &mut rows);
            if !filter.is_empty() && !named && !inner {
                rows.truncate(at);
            }
        }
        self.tree = rows;
        self.tree_stale = false;
    }

    // Files

    pub fn import_dialog(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                let _ = this.update(cx, |this, cx| this.import_paths(paths, cx));
            }
        })
        .detach();
    }

    /// Takes in exported Postman files: a collection becomes a file of the collections' folder,
    /// an environment one of the environments', the globals are added to the globals.
    pub fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let (mut collections, mut environments, mut requests) = (0, 0, 0);
        for path in paths {
            let read = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| postman_collection::read(&text).map_err(|e| e.to_string()));
            match read {
                Ok(File::Collection(data)) => {
                    requests += data.requests().len();
                    collections += 1;
                    let id = self.add_collection(data);
                    self.expanded.insert(id);
                    if let Err(error) = self.write_collection(id) {
                        self.toast(Tone::Error, error, cx);
                    }
                }
                Ok(File::Environment(data)) if data.is_globals() => {
                    for (key, value) in data.enabled() {
                        self.globals.set(&key, &value);
                    }
                    let _ = store::write(&store::globals_path(), &self.globals.to_json());
                    environments += 1;
                }
                Ok(File::Environment(data)) => {
                    let name = if data.name.is_empty() { "Imported environment".to_string() } else { data.name.clone() };
                    self.new_environment(&name, Some(data));
                    environments += 1;
                }
                Err(error) => self.toast(Tone::Error, format!("{}: {error}", file_name(&path)), cx),
            }
        }
        if collections + environments > 0 {
            let mut parts = Vec::new();
            if collections > 0 {
                parts.push(format!("{collections} {} with {requests} requests", if collections == 1 { "collection" } else { "collections" }));
                self.side = Side::Collections;
            }
            if environments > 0 {
                parts.push(format!("{environments} {}", if environments == 1 { "environment" } else { "environments" }));
            }
            self.toast(Tone::Success, format!("Imported {}.", parts.join(" and ")), cx);
            self.sidebar_open = true;
        }
        self.tree_stale = true;
        self.save_tabs();
        cx.notify();
    }

    /// Takes a collection in, under a file of its own.
    pub fn add_collection(&mut self, mut data: Collection) -> u64 {
        if data.info.name.trim().is_empty() {
            data.info.name = "Untitled collection".into();
        }
        // Whatever it was exported as, it is written as v2.1.
        data.info.schema = postman_collection::SCHEMA_V21.into();
        data.number(&mut self.next_id);
        let id = self.id();
        let path = store::collection_path(&data.info.name);
        self.collections.push(Coll { id, path, data });
        self.collections.sort_by_key(|c| c.data.info.name.to_lowercase());
        self.tree_stale = true;
        id
    }

    pub fn new_collection(&mut self, name: &str, cx: &mut Context<Self>) -> u64 {
        let id = self.add_collection(Collection::new(name));
        if let Err(error) = self.write_collection(id) {
            self.toast(Tone::Error, error, cx);
        }
        self.expanded.insert(id);
        self.save_tabs();
        cx.notify();
        id
    }

    pub fn ask_new_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            Prompt {
                title: "New collection".into(),
                message: "".into(),
                asks: true,
                confirm: "Create".into(),
                danger: false,
                more: Vec::new(),
                on_ok: Rc::new(|this, name, _, cx| {
                    this.side = Side::Collections;
                    this.new_collection(&name, cx);
                }),
            },
            window,
            cx,
        );
    }

    pub fn ask_new_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            Prompt {
                title: "New environment".into(),
                message: "".into(),
                asks: true,
                confirm: "Create".into(),
                danger: false,
                more: Vec::new(),
                on_ok: Rc::new(|this, name, window, cx| {
                    let env = this.new_environment(&name, None);
                    this.side = Side::Environments;
                    this.open_environment(Some(env), window, cx);
                }),
            },
            window,
            cx,
        );
    }

    /// Saves a file where the person says.
    fn export(&mut self, name: String, text: String, cx: &mut Context<Self>) {
        let folder = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = chosen.await {
                let written = store::write(&path, &text);
                let _ = this.update(cx, |this, cx| match written {
                    Ok(()) => this.toast(Tone::Success, format!("Exported to {}", path.display()), cx),
                    Err(error) => this.toast(Tone::Error, error, cx),
                });
            }
        })
        .detach();
    }

    // The tree's items

    /// The list a new item goes into: a folder's, or the collection's own.
    fn children_of(&mut self, coll: u64, parent: u64) -> Option<&mut Vec<Item>> {
        let c = self.coll_mut(coll)?;
        if parent == 0 { Some(&mut c.data.item) } else { c.data.find_mut(parent)?.item.as_mut() }
    }

    fn changed(&mut self, coll: u64, cx: &mut Context<Self>) {
        if let Err(error) = self.write_collection(coll) {
            self.toast(Tone::Error, error, cx);
        }
        self.tree_stale = true;
        self.save_tabs();
        cx.notify();
    }

    fn add_request(&mut self, coll: u64, parent: u64, window: &mut Window, cx: &mut Context<Self>) {
        let uid = self.id();
        let mut item = Item::request("New request", Request::new("GET", ""));
        item.uid = uid;
        let Some(children) = self.children_of(coll, parent) else { return };
        children.push(item);
        self.expanded.insert(coll);
        self.expanded.insert(parent);
        self.changed(coll, cx);
        self.open_request(coll, uid, window, cx);
        // The name is what one types first.
        if let Some(key) = self.tab().map(|tab| tab.key("name")) {
            self.focus_field(&key, window, cx);
            if let Some(field) = self.fields.get_mut(key.as_str()) {
                field.edit.select_all();
            }
        }
    }

    fn add_folder(&mut self, coll: u64, parent: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            Prompt {
                title: "New folder".into(),
                message: "".into(),
                asks: true,
                confirm: "Create".into(),
                danger: false,
                more: Vec::new(),
                on_ok: Rc::new(move |this, name, _, cx| {
                    let uid = this.id();
                    let mut folder = Item::folder(&name);
                    folder.uid = uid;
                    let Some(children) = this.children_of(coll, parent) else { return };
                    children.push(folder);
                    this.expanded.extend([coll, parent, uid]);
                    this.changed(coll, cx);
                }),
            },
            window,
            cx,
        );
    }

    fn rename(&mut self, coll: u64, uid: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.coll(coll) else { return };
        let current = match c.data.find(uid) {
            Some(item) => item.name.clone(),
            None => c.data.info.name.clone(),
        };
        self.ask_with(
            Prompt {
                title: "Rename".into(),
                message: "".into(),
                asks: true,
                confirm: "Rename".into(),
                danger: false,
                more: Vec::new(),
                on_ok: Rc::new(move |this, name, _, cx| {
                    let Some(c) = this.coll_mut(coll) else { return };
                    match c.data.find_mut(uid) {
                        Some(item) => item.name = name.clone(),
                        None => c.data.info.name = name.clone(),
                    }
                    // An open tab of it shows the new name.
                    let open = this.tabs.iter().find(|tab| match tab.target {
                        Target::Request { coll: c, item } | Target::Folder { coll: c, item } => c == coll && item == uid,
                        Target::Collection { coll: c } => c == coll && uid == 0,
                        _ => false,
                    });
                    if let Some(key) = open.map(|tab| tab.key("name")) {
                        this.set_text(&key, &name, cx);
                    }
                    this.changed(coll, cx);
                }),
            },
            &current,
            window,
            cx,
        );
    }

    fn duplicate(&mut self, coll: u64, uid: u64, cx: &mut Context<Self>) {
        let mut next = self.next_id;
        let Some((list, index)) = self.coll_mut(coll).and_then(|c| c.data.place_mut(uid)) else { return };
        let mut copy = list[index].clone();
        copy.name = format!("{} copy", copy.name);
        renumber(&mut copy, &mut next);
        list.insert(index + 1, copy);
        self.next_id = next;
        self.changed(coll, cx);
    }

    /// Puts on the clipboard where a row lives on disk and what it calls, worded so that it can be
    /// pasted into a chat with an AI as it is.
    fn copy_for_ai(&mut self, coll: u64, uid: u64, cx: &mut Context<Self>) {
        /// The indexes that lead to the item, as a JSON pointer into the collection's file.
        fn pointer(items: &[Item], uid: u64) -> Option<String> {
            items.iter().enumerate().find_map(|(index, item)| {
                if item.uid == uid {
                    Some(format!("/item/{index}"))
                } else {
                    let rest = pointer(item.item.as_deref()?, uid)?;
                    Some(format!("/item/{index}{rest}"))
                }
            })
        }
        let Some(c) = self.coll(coll) else { return };
        let file = c.path.display();
        let name = &c.data.info.name;
        let text = match c.data.find(uid) {
            None => format!(
                "REST Manager collection: a set of saved HTTP API requests, stored as a Postman Collection v2.1 JSON file.\n\
                 File: {file}\n\
                 Collection: {name}\n\
                 Requests: {}\n",
                c.data.requests().len()
            ),
            Some(item) => {
                let mut trail: Vec<&str> = c.data.ancestors(uid).unwrap_or_default().iter().map(|folder| folder.name.as_str()).collect();
                trail.push(&item.name);
                let trail = trail.join(" / ");
                let at = pointer(&c.data.item, uid).unwrap_or_default();
                match &item.request {
                    Some(request) => format!(
                        "REST Manager request: a saved HTTP API request, stored inside a Postman Collection v2.1 JSON file. \
                         The file holds its headers, body, authorization and scripts; {{{{name}}}} is a variable.\n\
                         File: {file}\n\
                         Collection: {name}\n\
                         Request: {trail}\n\
                         JSON pointer in the file: {at}\n\
                         API: {} {}\n",
                        request.method, request.url.raw
                    ),
                    None => format!(
                        "REST Manager folder: a group of saved HTTP API requests, stored inside a Postman Collection v2.1 JSON file.\n\
                         File: {file}\n\
                         Collection: {name}\n\
                         Folder: {trail}\n\
                         JSON pointer in the file: {at}\n"
                    ),
                }
            }
        };
        self.copy(text, cx);
    }

    fn delete(&mut self, coll: u64, uid: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.coll(coll) else { return };
        let (name, inside) = match c.data.find(uid) {
            Some(item) => {
                // Everything in a folder goes with it.
                fn count(item: &Item) -> usize {
                    item.item.as_ref().map_or(1, |children| children.iter().map(count).sum())
                }
                (item.name.clone(), if item.is_folder() { count(item) } else { 0 })
            }
            None => (c.data.info.name.clone(), c.data.requests().len()),
        };
        let message = match (uid, inside) {
            (0, n) => format!("The collection, its {n} requests and its file are deleted. This cannot be undone."),
            (_, 0) => "The request is deleted from the collection. This cannot be undone.".to_string(),
            (_, n) => format!("The folder and the {n} requests in it are deleted. This cannot be undone."),
        };
        self.ask(
            Prompt {
                title: format!("Delete {name}?").into(),
                message: message.into(),
                asks: false,
                confirm: "Delete".into(),
                danger: true,
                more: Vec::new(),
                on_ok: Rc::new(move |this, _, window, cx| {
                    if uid == 0 {
                        if let Some(index) = this.collections.iter().position(|c| c.id == coll) {
                            let gone = this.collections.remove(index);
                            if let Err(error) = std::fs::remove_file(&gone.path) {
                                this.toast(Tone::Error, format!("{} could not be deleted: {error}", gone.path.display()), cx);
                            }
                        }
                        this.drop_tabs_where(|target| target.coll() == Some(coll), window, cx);
                        this.tree_stale = true;
                        this.save_tabs();
                        cx.notify();
                        return;
                    }
                    let Some((list, index)) = this.coll_mut(coll).and_then(|c| c.data.place_mut(uid)) else { return };
                    list.remove(index);
                    // The tabs of what was in it close with it.
                    let left: Vec<Target> = this.tabs.iter().map(|tab| tab.target).collect();
                    let gone: Vec<Target> = left
                        .into_iter()
                        .filter(|target| match target {
                            Target::Request { coll: c, item } | Target::Folder { coll: c, item } => {
                                *c == coll && this.coll(coll).is_some_and(|c| c.data.find(*item).is_none())
                            }
                            _ => false,
                        })
                        .collect();
                    this.drop_tabs_where(|target| gone.contains(&target), window, cx);
                    this.changed(coll, cx);
                }),
            },
            window,
            cx,
        );
    }

    /// What can be done to a row of the tree, at the pointer.
    fn tree_menu(&mut self, row: &TreeRow, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let options: Vec<Opt> = match row.kind {
            Kind::Collection => vec![
                Opt::new("add-request", "Add a request"),
                Opt::new("add-folder", "Add a folder"),
                Opt::new("settings", "Variables, authorization, scripts"),
                Opt::new("rename", "Rename"),
                Opt::new("export", "Export as a Postman collection…"),
                Opt::new("reveal", "Show the file"),
                Opt::new("copy-for-ai", "Copy path for AI"),
                Opt::new("delete", "Delete"),
            ],
            Kind::Folder => vec![
                Opt::new("add-request", "Add a request"),
                Opt::new("add-folder", "Add a folder"),
                Opt::new("settings", "Authorization, scripts"),
                Opt::new("rename", "Rename"),
                Opt::new("duplicate", "Duplicate"),
                Opt::new("copy-for-ai", "Copy path for AI"),
                Opt::new("delete", "Delete"),
            ],
            Kind::Request => vec![
                Opt::new("open", "Open"),
                Opt::new("rename", "Rename"),
                Opt::new("duplicate", "Duplicate"),
                Opt::new("copy-for-ai", "Copy path for AI"),
                Opt::new("delete", "Delete"),
            ],
        };
        let (coll, uid) = (row.coll, row.uid);
        self.open_menu(
            "tree-menu",
            options,
            260.,
            at,
            Rc::new(move |this, option, window, cx| match option.value.as_ref() {
                "add-request" => this.add_request(coll, uid, window, cx),
                "add-folder" => this.add_folder(coll, uid, window, cx),
                "settings" => this.open_settings(coll, uid, window, cx),
                "open" => this.open_request(coll, uid, window, cx),
                "rename" => this.rename(coll, uid, window, cx),
                "duplicate" => this.duplicate(coll, uid, cx),
                "copy-for-ai" => this.copy_for_ai(coll, uid, cx),
                "delete" => this.delete(coll, uid, window, cx),
                "export" => {
                    if let Some(c) = this.coll(coll) {
                        let (name, text) = (file_name(&c.path), c.data.to_json());
                        this.export(name, text, cx);
                    }
                }
                "reveal" => {
                    if let Some(c) = this.coll(coll) {
                        cx.reveal_path(&c.path);
                    }
                }
                _ => {}
            }),
            window,
            cx,
        );
    }

    fn environment_menu(&mut self, env: u64, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let options = vec![
            Opt::new("use", "Use for requests"),
            Opt::new("edit", "Edit"),
            Opt::new("duplicate", "Duplicate"),
            Opt::new("export", "Export as a Postman environment…"),
            Opt::new("delete", "Delete"),
        ];
        self.open_menu(
            "environment-menu",
            options,
            260.,
            at,
            Rc::new(move |this, option, window, cx| {
                let Some(found) = this.environments.iter().find(|e| e.id == env) else { return };
                match option.value.as_ref() {
                    "use" => {
                        let file = file_name(&found.path);
                        this.use_environment(&file, cx);
                    }
                    "edit" => this.open_environment(Some(env), window, cx),
                    "duplicate" => {
                        let (name, mut data) = (format!("{} copy", found.data.name), found.data.clone());
                        // A copy is an environment of its own.
                        data.id = None;
                        this.new_environment(&name, Some(data));
                        cx.notify();
                    }
                    "export" => {
                        let (name, text) = (file_name(&found.path), found.data.to_json());
                        this.export(name, text, cx);
                    }
                    "delete" => {
                        let name = found.data.name.clone();
                        this.ask(
                            Prompt {
                                title: format!("Delete {name}?").into(),
                                message: "The environment and its file are deleted. This cannot be undone.".into(),
                                asks: false,
                                confirm: "Delete".into(),
                                danger: true,
                                more: Vec::new(),
                                on_ok: Rc::new(move |this, _, window, cx| {
                                    if let Some(index) = this.environments.iter().position(|e| e.id == env) {
                                        let Env { path, .. } = this.environments.remove(index);
                                        let _ = std::fs::remove_file(path);
                                    }
                                    this.drop_tabs_where(|target| target == Target::Environment { env }, window, cx);
                                    cx.notify();
                                }),
                            },
                            window,
                            cx,
                        );
                    }
                    _ => {}
                }
            }),
            window,
            cx,
        );
    }

    fn tree_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let shown = self.tab().map(|tab| tab.target);
        // A row is as wide as the sidebar and no wider: a long name ends in an ellipsis, and the
        // row's buttons stay in sight.
        let width = self.settings.sidebar_width;
        let mut out = Vec::new();
        for index in range {
            let Some(row) = self.tree.get(index).cloned() else { break };
            let on = match shown {
                Some(Target::Request { coll, item } | Target::Folder { coll, item }) => coll == row.coll && item == row.uid,
                Some(Target::Collection { coll }) => coll == row.coll && row.uid == 0,
                _ => false,
            };
            let lead: AnyElement = match row.kind {
                Kind::Request => div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(px(34.))
                    .font_family(theme::MONO)
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(method_colour(&row.method, &t))
                    .child(SharedString::from(method_short(&row.method).to_string()))
                    .into_any_element(),
                kind => div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .child(ui::icon(if row.open { "chevron-down" } else { "chevron-right" }, 12., t.muted))
                    .child(ui::icon(
                        match (kind, row.open) {
                            (Kind::Collection, _) => "box",
                            (_, true) => "folder-open",
                            _ => "folder",
                        },
                        13.,
                        if kind == Kind::Collection { t.accent } else { t.muted },
                    ))
                    .into_any_element(),
            };
            let (menu_row, click_row, press_row, add_row) = (row.clone(), row.clone(), row.clone(), row.clone());
            let small = |name: &'static str, icon: &'static str| {
                div()
                    .id(gpui::ElementId::NamedInteger(name.into(), index as u64))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .rounded(px(theme::RADIUS))
                    .hover(move |s| s.bg(t.element_selected))
                    .child(ui::icon(icon, 13., t.muted))
            };
            // Only the row under the pointer has them: elsewhere the name has the room.
            let buttons = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .when(row.kind != Kind::Request, |d| {
                    d.child(small("tree-add", "plus").on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.add_request(add_row.coll, add_row.uid, window, cx);
                    })))
                })
                .child(small("tree-more", "more").on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.tree_menu(&menu_row, event.position(), window, cx);
                })));
            out.push(
                div()
                    .id(gpui::ElementId::NamedInteger("tree".into(), index as u64))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .w(px(width))
                    .overflow_hidden()
                    .h(px(24.))
                    .pl(px(8. + 14. * row.depth as f32))
                    .pr(px(14.))
                    .cursor_pointer()
                    .text_size(px(theme::TEXT))
                    .text_color(if row.kind == Kind::Request && !on { t.muted } else { t.text })
                    .when(row.kind == Kind::Collection, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(on, |d| d.bg(t.element_selected))
                    .hover(move |s| s.bg(t.element_hover))
                    .child(lead)
                    .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
                    .when(self.tree_hover == Some(index), |d| d.child(buttons))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.tree_hover = Some(index);
                        } else if this.tree_hover == Some(index) {
                            this.tree_hover = None;
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| this.tree_menu(&press_row, event.position, window, cx)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let row = &click_row;
                        match row.kind {
                            Kind::Request => this.open_request(row.coll, row.uid, window, cx),
                            _ => {
                                let key = if row.uid == 0 { row.coll } else { row.uid };
                                if !this.expanded.remove(&key) {
                                    this.expanded.insert(key);
                                }
                                this.tree_stale = true;
                                this.save_tabs();
                                cx.notify();
                            }
                        }
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}

/// A small tab of the sidebar's head.
fn mode(this: &Workspace, side: Side, icon: &'static str, label: &'static str, cx: &mut Context<Workspace>) -> impl IntoElement {
    let t = this.theme;
    let on = this.side == side;
    div()
        .id(label)
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(theme::RADIUS))
        .cursor_pointer()
        .text_size(px(theme::SMALL))
        .text_color(if on { t.text } else { t.muted })
        .when(on, |d| d.bg(t.element_selected))
        .hover(move |s| s.bg(t.element_hover).text_color(t.text))
        .child(ui::icon(icon, 13., if on { t.accent } else { t.muted }))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.side = side;
            cx.notify();
        }))
}

pub fn render(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let width = this.settings.sidebar_width;
    let head = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(theme::TABBAR))
        .px(px(6.))
        .border_b_1()
        .border_color(t.border_variant)
        .child(mode(this, Side::Collections, "box", "Collections", cx))
        .child(mode(this, Side::Environments, "globe", "Environments", cx))
        .child(mode(this, Side::History, "history", "History", cx));
    let body: AnyElement = match this.side {
        Side::Collections => collections(this, width, window, cx).into_any_element(),
        Side::Environments => environments(this, cx).into_any_element(),
        Side::History => history(this, cx).into_any_element(),
    };
    div().flex().flex_col().flex_none().w(px(width)).min_h_0().bg(t.surface).child(head).child(body)
}

fn collections(this: &mut Workspace, width: f32, window: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    if this.tree_stale {
        this.rebuild_tree();
    }
    let only_collections = this.settings.filter_collections;
    let filter = this.input(
        "tree-filter",
        if only_collections { "Filter by collection name" } else { "Filter by name or address" },
        Input {
            width: Some(width - 20. - 106.),
            icon: Some("search"),
            on_edit: Some(run(|this, _, _| this.tree_stale = true)),
            ..Default::default()
        },
        window,
        cx,
    );
    let tools = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(10.))
        .py(px(8.))
        .child(filter)
        .child(
            ui::icon_button(
                "filter-scope",
                "box",
                if only_collections {
                    "Filtering by collection name only. Click to filter by the names and addresses of everything"
                } else {
                    "Filtering by the names and addresses of everything. Click to filter by collection name only"
                },
                if only_collections { Tone::Accent } else { Tone::Neutral },
                &t,
            )
            .when(only_collections, |d| d.bg(t.element_selected))
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings.filter_collections = !this.settings.filter_collections;
                this.settings.save();
                this.tree_stale = true;
                cx.notify();
            })),
        )
        .child(
            ui::icon_button("reload", "refresh", "Reload from disk: what another program wrote to the files", Tone::Neutral, &t)
                .on_click(cx.listener(|this, _, window, cx| this.reload(true, window, cx))),
        )
        .child(
            ui::icon_button("import", "upload", "Import files, or migrate a whole Postman account", Tone::Neutral, &t)
                .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| this.import_menu(event.position(), window, cx))),
        )
        .child(
            ui::icon_button("new-collection", "plus", "New collection", Tone::Neutral, &t)
                .on_click(cx.listener(|this, _, window, cx| this.ask_new_collection(window, cx))),
        );
    if this.collections.is_empty() {
        return div().flex().flex_col().flex_1().min_h_0().child(tools).child(
            ui::empty("box", "No collections yet", "Import the JSON files Postman exports, or drop them here.", &t).child(
                div().pt(px(8.)).child(
                    ui::button("import-first", "Import or migrate…", ui::Kind::Primary, &t)
                        .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| this.import_menu(event.position(), window, cx))),
                ),
            ),
        );
    }
    let list = uniform_list(
        "tree",
        this.tree.len(),
        cx.processor(|this: &mut Workspace, range: std::ops::Range<usize>, _window, cx| this.tree_rows(range, cx)),
    )
    .track_scroll(&this.tree_list)
    .flex_1()
    .min_h_0();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(tools)
        .child(div().relative().flex().flex_col().flex_1().min_h_0().child(list).child(this.tree_bar.bar(&t)))
        .when(this.tree.is_empty(), |d| {
            d.child(div().px(px(12.)).py(px(8.)).text_size(px(theme::SMALL)).text_color(t.placeholder).child("Nothing matches the filter."))
        })
}

fn environments(this: &mut Workspace, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    let used = this.environment().map(|env| env.id);
    let shown = this.tab().map(|tab| tab.target);
    let row = |id: SharedString, name: SharedString, icon: &'static str, on: bool, used: bool| {
        div()
            .id(gpui::ElementId::Name(id))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(26.))
            .px(px(12.))
            .cursor_pointer()
            .text_size(px(theme::TEXT))
            .when(on, |d| d.bg(t.element_selected))
            .hover(move |s| s.bg(t.element_hover))
            .child(ui::icon(icon, 13., if used { t.accent } else { t.muted }))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(used, |d| d.child(ui::badge("in use", Tone::Accent, &t)))
    };
    let mut list = div().id("environments").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().py(px(4.));
    list = list.child(
        row("env-globals".into(), "Globals".into(), "globe", shown == Some(Target::Globals), false)
            .on_click(cx.listener(|this, _, window, cx| this.open_environment(None, window, cx))),
    );
    for env in &this.environments {
        let id = env.id;
        list = list.child(
            row(format!("env-{id}").into(), env.data.name.clone().into(), "flask", shown == Some(Target::Environment { env: id }), used == Some(id))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| this.environment_menu(id, event.position, window, cx)),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.open_environment(Some(id), window, cx))),
        );
    }
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(8.))
                .child(
                    ui::button("new-environment", "New environment", ui::Kind::Default, &t)
                        .on_click(cx.listener(|this, _, window, cx| this.ask_new_environment(window, cx))),
                )
                .child(
                    ui::icon_button("import-environment", "upload", "Import Postman environments", Tone::Neutral, &t)
                        .on_click(cx.listener(|this, _, _, cx| this.import_dialog(cx))),
                ),
        )
        .child(list)
        .child(
            div()
                .flex_none()
                .px(px(12.))
                .py(px(8.))
                .text_size(px(theme::TINY))
                .text_color(t.placeholder)
                .child("A variable is looked for in the environment in use, then in the collection, then in the globals. Right-click an environment for more."),
        )
}

fn history(this: &mut Workspace, cx: &mut Context<Workspace>) -> Div {
    let t = this.theme;
    if this.history.is_empty() {
        return div().flex().flex_col().flex_1().child(ui::empty("history", "Nothing was sent yet", "The requests you send are listed here.", &t));
    }
    let mut list = div().id("history").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().py(px(4.));
    for (index, past) in this.history.iter().enumerate().take(200) {
        let method = past.request.method.to_uppercase();
        let tone = match past.code {
            0 => Tone::Error,
            200..=299 => Tone::Success,
            300..=399 => Tone::Accent,
            400..=499 => Tone::Warning,
            _ => Tone::Error,
        };
        // The time of day; the day too when it was not today.
        let when = past.at.get(11..19).unwrap_or("").to_string();
        list = list.child(
            div()
                .id(gpui::ElementId::NamedInteger("past".into(), index as u64))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(1.))
                .h(px(40.))
                .px(px(12.))
                .cursor_pointer()
                .hover(move |s| s.bg(t.element_hover))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_none()
                                .font_family(theme::MONO)
                                .text_size(px(10.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(method_colour(&method, &t))
                                .child(SharedString::from(method_short(&method).to_string())),
                        )
                        .child(div().flex_1().min_w_0().truncate().text_size(px(theme::SMALL)).child(SharedString::from(past.name.clone())))
                        .child(ui::badge(if past.code == 0 { "failed".to_string() } else { past.code.to_string() }, tone, &t)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(theme::TINY))
                        .text_color(t.placeholder)
                        .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).child(SharedString::from(past.url.clone())))
                        .child(div().flex_none().child(format!("{when} · {} ms", past.ms))),
                )
                .tooltip(ui::tip(format!("{} {}\n{}", method, past.url, past.at)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(past) = this.history.get(index).cloned() {
                        this.new_request(Some((&past.name, past.request)), window, cx);
                    }
                })),
        );
    }
    div().flex().flex_col().flex_1().min_h_0().child(list)
}
