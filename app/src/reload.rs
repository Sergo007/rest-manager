//! Reading again what another program wrote: an editor, git, an AI assistant asked to fill a
//! request in. The app looks at its folder every second ([`store::changed`]) and reads the files
//! that are not as it left them; ⌘R reads them all.
//!
//! The items of a file that is read again keep their handles, so the open tabs, the open folders
//! and the sections last looked at stay with them. A tab nobody edited shows what the file has
//! now; one with changes keeps them, and says so.

use crate::app::{Coll, Env, Workspace};
use crate::store;
use crate::tab::Target;
use crate::ui::Tone;
use gpui::{Context, Window};
use postman_collection::{Collection, Item};

/// Gives the items of `new` the handles of the items of `old` they are: the one of the same
/// Postman id, else of the same name, else at the same place; a folder is never a request.
/// What is left is new, and keeps the handle it was numbered with.
fn carry(old: &[Item], new: &mut [Item]) {
    fn id(item: &Item) -> Option<&str> {
        item.extra.get("id").and_then(|id| id.as_str())
    }
    let by_id = |_: usize, a: &Item, _: usize, b: &Item| id(a).is_some() && id(a) == id(b);
    let by_name = |_: usize, a: &Item, _: usize, b: &Item| a.name == b.name;
    let by_place = |i: usize, _: &Item, j: usize, _: &Item| i == j;
    let passes: [&dyn Fn(usize, &Item, usize, &Item) -> bool; 3] = [&by_id, &by_name, &by_place];
    let mut taken = vec![false; old.len()];
    let mut from: Vec<Option<usize>> = vec![None; new.len()];
    for same in passes {
        for (j, b) in new.iter().enumerate() {
            if from[j].is_some() {
                continue;
            }
            let found = (0..old.len()).find(|&i| !taken[i] && old[i].is_folder() == b.is_folder() && same(i, &old[i], j, b));
            if let Some(i) = found {
                taken[i] = true;
                from[j] = Some(i);
            }
        }
    }
    for (j, b) in new.iter_mut().enumerate() {
        let Some(i) = from[j] else { continue };
        b.uid = old[i].uid;
        if let (Some(was), Some(now)) = (&old[i].item, &mut b.item) {
            carry(was, now);
        }
    }
}

/// Whether a folder's tab would show the same: its content is not its tab's.
fn same_folder(a: &Item, b: &Item) -> bool {
    a.name == b.name && a.description == b.description && a.auth == b.auth && a.event == b.event && a.extra == b.extra
}

fn same_collection(a: &Collection, b: &Collection) -> bool {
    a.info == b.info && a.auth == b.auth && a.event == b.event && a.variable == b.variable && a.extra == b.extra
}

/// `A, B and 3 more`.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, rest @ ..] => format!("{first}, {second} and {} more", rest.len()),
    }
}

impl Workspace {
    /// Reads again the files that another program changed. `asked`: the person did, so every
    /// file is read, and they are told when nothing differs.
    pub fn reload(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let found = store::changed(asked);
        if found.is_empty() && !asked {
            return;
        }
        // What differs, for the person; and the tabs whose changes stand against the file's.
        let (mut names, mut unsaved, mut orphans) = (Vec::new(), Vec::new(), Vec::new());
        for path in found.collections {
            let mut data = match store::collection(&path) {
                Ok(data) => data,
                Err(error) => {
                    self.toast(Tone::Error, format!("Not read: {error}"), cx);
                    continue;
                }
            };
            data.number(&mut self.next_id);
            let Some(at) = self.collections.iter().position(|c| c.path == path) else {
                names.push(data.info.name.clone());
                let id = self.id();
                self.collections.push(Coll { id, path, data });
                continue;
            };
            carry(&self.collections[at].data.item, &mut data.item);
            if self.collections[at].data == data {
                continue;
            }
            names.push(data.info.name.clone());
            let coll = self.collections[at].id;
            let old = std::mem::replace(&mut self.collections[at].data, data);
            for index in (0..self.tabs.len()).rev() {
                let tab = &self.tabs[index];
                if tab.target.coll() != Some(coll) {
                    continue;
                }
                let now = &self.collections[at].data;
                // `None`: what the tab shows is no longer in the file.
                let same = match tab.target {
                    Target::Request { item, .. } => now.find(item).map(|b| old.find(item).is_some_and(|a| a == b)),
                    Target::Folder { item, .. } => now.find(item).map(|b| old.find(item).is_some_and(|a| same_folder(a, b))),
                    _ => Some(same_collection(&old, now)),
                };
                match same {
                    Some(true) => {}
                    Some(false) if tab.dirty => unsaved.push(self.tab_name(tab)),
                    Some(false) => {
                        self.refill_tab(index, cx);
                    }
                    None => self.lose_tab(index, &mut orphans, window, cx),
                }
            }
        }
        for path in found.environments {
            let data = match store::environment(&path) {
                Ok(data) => data,
                Err(error) => {
                    self.toast(Tone::Error, format!("Not read: {error}"), cx);
                    continue;
                }
            };
            let Some(at) = self.environments.iter().position(|e| e.path == path) else {
                names.push(data.name.clone());
                let id = self.id();
                self.environments.push(Env { id, path, data });
                continue;
            };
            if self.environments[at].data == data {
                continue;
            }
            names.push(data.name.clone());
            self.environments[at].data = data;
            self.reshow(Target::Environment { env: self.environments[at].id }, &mut unsaved, cx);
        }
        if found.globals {
            let globals = store::globals();
            if globals != self.globals {
                names.push("the globals".into());
                self.globals = globals;
                self.reshow(Target::Globals, &mut unsaved, cx);
            }
        }
        for path in found.gone {
            if let Some(at) = self.collections.iter().position(|c| c.path == path) {
                let gone = self.collections.remove(at);
                names.push(format!("{} (its file is gone)", gone.data.info.name));
                for index in (0..self.tabs.len()).rev() {
                    if self.tabs[index].target.coll() == Some(gone.id) {
                        self.lose_tab(index, &mut orphans, window, cx);
                    }
                }
            } else if let Some(at) = self.environments.iter().position(|e| e.path == path) {
                let gone = self.environments.remove(at);
                names.push(format!("{} (its file is gone)", gone.data.name));
                self.drop_tabs_where(|target| target == Target::Environment { env: gone.id }, window, cx);
            }
        }
        if !unsaved.is_empty() {
            let (they, have) = if unsaved.len() == 1 { ("it", "has") } else { ("they", "have") };
            self.toast(
                Tone::Warning,
                format!(
                    "{} changed on disk, and {they} {have} changes here that are not saved. Save keeps what is here; close the tab without saving to see the file's.",
                    listed(&unsaved)
                ),
                cx,
            );
        }
        if !orphans.is_empty() {
            let (it, is) = if orphans.len() == 1 { ("it", "is") } else { ("they", "are") };
            self.toast(
                Tone::Warning,
                format!("{} {is} no longer on disk; {it} had changes, and {is} kept as a new request.", listed(&orphans)),
                cx,
            );
        }
        if names.is_empty() {
            if asked && unsaved.is_empty() && orphans.is_empty() {
                self.toast(Tone::Neutral, "Nothing on disk differs from what is here.", cx);
            }
            return;
        }
        self.collections.sort_by_key(|c| c.data.info.name.to_lowercase());
        self.environments.sort_by_key(|e| e.data.name.to_lowercase());
        self.tree_stale = true;
        self.save_tabs();
        self.toast(Tone::Success, format!("Read again from disk: {}.", listed(&names)), cx);
        cx.notify();
    }

    /// The tab of an environment or of the globals shows the file's again, unless it has changes.
    fn reshow(&mut self, target: Target, unsaved: &mut Vec<String>, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.target == target) else { return };
        if self.tabs[index].dirty {
            unsaved.push(self.tab_name(&self.tabs[index]));
        } else {
            self.refill_tab(index, cx);
        }
    }

    /// A tab whose request, folder or collection is no longer in the file closes. A request
    /// with changes is not thrown away with it: it stays, as one that is in no collection.
    fn lose_tab(&mut self, index: usize, orphans: &mut Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[index];
        if tab.dirty && matches!(tab.target, Target::Request { .. }) {
            orphans.push(self.tab_name(tab));
            let tab = &mut self.tabs[index];
            tab.target = Target::Scratch;
            tab.examples.clear();
            tab.example = None;
        } else {
            self.drop_tab(index, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use postman_collection::Request;

    fn names(items: &[Item]) -> Vec<(String, u64)> {
        items.iter().map(|item| (item.name.clone(), item.uid)).collect()
    }

    #[test]
    fn items_keep_their_handles_when_the_file_is_read_again() {
        let request = |name: &str| Item::request(name, Request::new("GET", "https://example.com"));
        let mut folder = Item::folder("custom");
        folder.item = Some(vec![request("a"), request("b"), request("c")]);
        let mut old = Collection::new("C");
        old.item = vec![folder.clone(), request("top")];
        let mut next = 0;
        old.number(&mut next);
        // custom 1, a 2, b 3, c 4, top 5

        // `b` is renamed where it stands, `a` is gone, `d` is new, and `top` moved before the folder.
        let mut folder = Item::folder("custom");
        folder.item = Some(vec![request("b renamed"), request("c"), request("d")]);
        let mut new = Collection::new("C");
        new.item = vec![request("top"), folder];
        new.number(&mut next);
        carry(&old.item, &mut new.item);
        assert_eq!(names(&new.item), vec![("top".to_string(), 5), ("custom".to_string(), 1)]);
        // `c` by its name; `b renamed` takes the place it has, which was `a`'s; `d` is new.
        let inside = names(new.item[1].item.as_deref().unwrap());
        assert_eq!(inside[1], ("c".to_string(), 4));
        assert_eq!(inside[0], ("b renamed".to_string(), 2));
        assert!(inside[2].1 > 5);

        // A Postman id tells more than a name does.
        let with_id = |name: &str, id: &str| {
            let mut item = request(name);
            item.extra.insert("id".into(), id.into());
            item
        };
        let mut old = vec![with_id("x", "1"), with_id("y", "2")];
        old[0].uid = 10;
        old[1].uid = 11;
        let mut new = vec![with_id("y", "1"), with_id("x", "2")];
        carry(&old, &mut new);
        assert_eq!(names(&new), vec![("y".to_string(), 10), ("x".to_string(), 11)]);
    }
}
