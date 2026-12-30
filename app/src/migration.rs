//! Bringing everything over from another program's account, from inside the app: today
//! Postman's, through its API (`crates/migrate`). The key is asked for once, used for this run
//! and kept nowhere. What is brought is added as it arrives, so what came stays when the rest
//! fails or is stopped; what the app has already (by the ids the files carry) is not fetched again.

use crate::app::{Prompt, Side, Workspace};
use crate::ui::Tone;
use crate::widgets::Opt;
use ::migrate::{Event, Known};
use gpui::{Context, Pixels, Point, Task, Window};
use gpui_tokio::Tokio;
use rest_engine::Level;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// A migration that is running.
pub struct Migration {
    /// The program it is from, for the messages.
    pub source: &'static str,
    /// How many are to be fetched; 0 until the account is listed.
    pub total: usize,
    pub done: usize,
    collections: usize,
    environments: usize,
    requests: usize,
    had: usize,
    failed: Vec<String>,
    /// What arrived and was not taken in yet.
    events: Arc<Mutex<Vec<Event>>>,
    _task: Task<()>,
}

impl Workspace {
    /// The ways to bring things in, at the pointer: files, or a whole account.
    pub fn import_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let options = vec![
            Opt::new("files", "Import Postman files…"),
            Opt::new("postman", "Migrate everything from a Postman account…"),
        ];
        self.open_menu(
            "import-menu",
            options,
            330.,
            at,
            Rc::new(|this, option, window, cx| match option.value.as_ref() {
                "files" => this.import_dialog(cx),
                "postman" => this.ask_postman_key(window, cx),
                _ => {}
            }),
            window,
            cx,
        );
    }

    pub fn ask_postman_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.migration.is_some() {
            self.toast(Tone::Warning, "A migration is running already.", cx);
            return;
        }
        self.ask_secret(
            Prompt {
                title: "Migrate from Postman".into(),
                message: "Every collection and environment of every workspace of the account is copied here; nothing is changed in Postman. \
                          Paste an API key: Postman → Settings → API keys → Generate API key. It is used for this run only and is not kept; \
                          delete it in Postman afterwards."
                    .into(),
                asks: true,
                confirm: "Migrate".into(),
                danger: false,
                more: Vec::new(),
                on_ok: Rc::new(|this, key, _, cx| this.migrate_postman(key, cx)),
            },
            window,
            cx,
        );
    }

    pub fn migrate_postman(&mut self, key: String, cx: &mut Context<Self>) {
        let known = Known {
            collections: self.collections.iter().filter_map(|c| c.data.info.postman_id.clone()).collect(),
            environments: self.environments.iter().filter_map(|e| e.data.id.clone()).collect(),
        };
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let sink: ::migrate::Sink = {
            let events = events.clone();
            Arc::new(move |event| events.lock().unwrap_or_else(|e| e.into_inner()).push(event))
        };
        // A debug build can be pointed at another address: a check against a server that answers as Postman's does.
        let base = std::env::var("REST_MANAGER_POSTMAN_API").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| ::migrate::postman::API.to_string());
        let work = Tokio::spawn(cx, async move {
            ::migrate::postman::fetch_from(&base, &key, known, sink, std::time::Duration::from_secs(120)).await
        });
        let task = cx.spawn(async move |this, cx| {
            let result = work.await.unwrap_or_else(|error| Err(format!("The migration was stopped: {error}")));
            let _ = this.update(cx, |this, cx| this.migrated(result, cx));
        });
        self.migration = Some(Migration {
            source: "Postman",
            total: 0,
            done: 0,
            collections: 0,
            environments: 0,
            requests: 0,
            had: 0,
            failed: Vec::new(),
            events,
            _task: task,
        });
        self.console_line(Level::Info, "Migrating from Postman: listing the account…");
        cx.notify();
    }

    /// Takes in what a running migration has brought so far.
    pub fn drain_migration(&mut self, cx: &mut Context<Self>) {
        let Some(migration) = &self.migration else { return };
        let events = std::mem::take(&mut *migration.events.lock().unwrap_or_else(|e| e.into_inner()));
        for event in events {
            match event {
                Event::Found { workspaces, collections, environments, to_fetch } => {
                    self.console_line(
                        Level::Info,
                        &format!(
                            "Postman has {collections} collections and {environments} environments in {workspaces} workspaces; {} are here already.",
                            collections + environments - to_fetch
                        ),
                    );
                    if let Some(migration) = &mut self.migration {
                        migration.total = to_fetch;
                        migration.had = collections + environments - to_fetch;
                    }
                }
                Event::Collection { data, workspace } => {
                    let (name, requests) = (data.info.name.clone(), data.requests().len());
                    let id = self.add_collection(*data);
                    if let Err(error) = self.write_collection(id) {
                        self.toast(Tone::Error, error, cx);
                    }
                    self.console_line(Level::Log, &format!("  collection   {name}  ({requests} requests){}", from(&workspace)));
                    if let Some(migration) = &mut self.migration {
                        migration.done += 1;
                        migration.collections += 1;
                        migration.requests += requests;
                    }
                }
                Event::Environment { data, workspace } => {
                    let name = if data.name.trim().is_empty() { "Untitled environment".to_string() } else { data.name.clone() };
                    self.new_environment(&name, Some(data));
                    self.console_line(Level::Log, &format!("  environment  {name}{}", from(&workspace)));
                    if let Some(migration) = &mut self.migration {
                        migration.done += 1;
                        migration.environments += 1;
                    }
                }
                Event::Failed { name, error } => {
                    self.console_line(Level::Error, &format!("  not brought  {name}: {error}"));
                    if let Some(migration) = &mut self.migration {
                        migration.done += 1;
                        migration.failed.push(name);
                    }
                }
            }
        }
    }

    /// The migration ended: by itself, or with the error of the whole.
    fn migrated(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.drain_migration(cx);
        let Some(migration) = self.migration.take() else { return };
        self.tree_stale = true;
        self.save_tabs();
        if let Err(error) = result {
            self.console_line(Level::Error, &error);
            self.toast(Tone::Error, error, cx);
            return;
        }
        let mut text = format!(
            "Migrated from {}: {} collections with {} requests and {} environments.",
            migration.source, migration.collections, migration.requests, migration.environments
        );
        if migration.had > 0 {
            text.push_str(&format!(" {} were here already.", migration.had));
        }
        if !migration.failed.is_empty() {
            text.push_str(&format!(" Not brought: {}. The console says why; migrate again for these.", migration.failed.join(", ")));
        }
        text.push_str(" Postman's API gives only the initial values of variables: check the ones that held tokens.");
        self.console_line(Level::Info, &text);
        self.side = Side::Collections;
        self.sidebar_open = true; 
        self.toast(if migration.failed.is_empty() { Tone::Success } else { Tone::Warning }, text, cx);
    }

    /// Stops a running migration; what it brought stays.
    pub fn stop_migration(&mut self, cx: &mut Context<Self>) {
        self.drain_migration(cx);
        if let Some(migration) = self.migration.take() {
            self.tree_stale = true;
            self.save_tabs();
            let text = format!("The migration from {} was stopped; the {} that were brought are kept.", migration.source, migration.done);
            self.console_line(Level::Warn, &text);
            self.toast(Tone::Warning, text, cx);
        }
    }
}

fn from(workspace: &str) -> String {
    if workspace.is_empty() { String::new() } else { format!("  ·  workspace {workspace}") }
}
