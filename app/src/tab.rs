//! A tab: a request, a folder, a collection, an environment or the client certificates as they are being edited, and for a
//! request what came back when it was sent. Nothing touches the collection until the tab is
//! saved; Send sends what the tab shows.
//!
//! The one-line texts of a tab (the address, a row's key and value) live in the workspace's
//! fields under keys that start with the tab's (`t7:url`, `t7:r31:k`); the texts of many lines
//! are the tab's own editors.

use crate::app::{Coll, Workspace, run};
use crate::code_edit::{CodeEdit, Syntax};
use crate::json;
use crate::store::{HostCert, Past};
use crate::ui::Tone;
use gpui::{Context, Task, Window};
use gpui_tokio::Tokio;
use postman_collection::{Auth, Body, Certificate, Environment, Event, Item, Pair, Request, set_description, set_script, url, vars::Scopes};
use rest_engine::{HostCertificate, Job, Level, Log, Options, Outcome, Script};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Request { coll: u64, item: u64 },
    /// A request that is in no collection yet.
    Scratch,
    Folder { coll: u64, item: u64 },
    Collection { coll: u64 },
    Environment { env: u64 },
    Globals,
    /// The client certificates by host, of the settings.
    Certificates,
}

impl Target {
    pub fn is_request(self) -> bool {
        matches!(self, Target::Request { .. } | Target::Scratch)
    }

    pub fn coll(self) -> Option<u64> {
        match self {
            Target::Request { coll, .. } | Target::Folder { coll, .. } | Target::Collection { coll } => Some(coll),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Params,
    Auth,
    Headers,
    Body,
    Scripts,
    Overview,
    Variables,
    /// The client certificate: of a request, a folder, a collection; or the list of them by host.
    Certificate,
}

impl Section {
    /// The section a tab opens at, when no other was chosen for what it shows.
    pub fn first(target: Target) -> Self {
        match target {
            Target::Request { .. } | Target::Scratch => Section::Params,
            Target::Environment { .. } | Target::Globals => Section::Variables,
            Target::Folder { .. } | Target::Collection { .. } => Section::Overview,
            Target::Certificates => Section::Certificate,
        }
    }

    /// Whether a tab of `target` has the section.
    pub fn fits(self, target: Target) -> bool {
        match target {
            Target::Request { .. } | Target::Scratch => self != Section::Variables,
            Target::Collection { .. } => {
                matches!(self, Section::Overview | Section::Variables | Section::Auth | Section::Certificate | Section::Scripts)
            }
            Target::Folder { .. } => matches!(self, Section::Overview | Section::Auth | Section::Certificate | Section::Scripts),
            Target::Environment { .. } | Target::Globals => self == Section::Variables,
            Target::Certificates => self == Section::Certificate,
        }
    }

    /// The name the settings keep it under.
    pub fn name(self) -> &'static str {
        match self {
            Section::Params => "params",
            Section::Auth => "auth",
            Section::Headers => "headers",
            Section::Body => "body",
            Section::Scripts => "scripts",
            Section::Overview => "overview",
            Section::Variables => "variables",
            Section::Certificate => "certificate",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        [Section::Params, Section::Auth, Section::Headers, Section::Body, Section::Scripts, Section::Overview, Section::Variables, Section::Certificate]
            .into_iter()
            .find(|section| section.name() == name)
    }
}

/// The parts of what came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Body,
    Headers,
    Tests,
    Request,
}

/// A row of a table. Its key, value and description are fields of the workspace.
pub struct Row {
    pub id: u64,
    pub on: bool,
    /// A form field that is a file: its value is the file's path.
    pub file: bool,
    /// The row as the file had it, for what the table does not show.
    base: Option<Pair>,
}

/// The tables of a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Query,
    Path,
    Headers,
    Urlencoded,
    Form,
    Variables,
}

pub struct Sending {
    pub started: Instant,
    /// What the engine told the console and was not shown yet.
    pub logs: Arc<Mutex<Vec<Log>>>,
    _task: Task<()>,
}

pub struct Tab {
    pub id: u64,
    pub target: Target,
    pub dirty: bool,
    pub section: Section,
    pub method: String,
    pub query: Vec<Row>,
    pub path: Vec<Row>,
    pub headers: Vec<Row>,
    pub urlencoded: Vec<Row>,
    pub form: Vec<Row>,
    pub variables: Vec<Row>,
    /// `inherit`, `noauth`, `bearer`, `basic`, `apikey`, or another kind kept as the file has it.
    pub auth: String,
    /// Where an API key goes: `header` or `query`.
    pub auth_in: String,
    auth_base: Option<Auth>,
    /// The client certificate: `inherit` (the parent's, and after the collection the one of the
    /// host), `none`, or `own`, whose files are the fields `cert:crt`, `cert:key`, `cert:pfx`.
    pub cert: String,
    /// The rows of the client certificates by host; their fields are `h<row>:host`, `h<row>:crt`…
    pub hosts: Vec<u64>,
    /// `none`, `raw`, `urlencoded`, `formdata`, `file`, `graphql`.
    pub body_mode: String,
    /// What a raw body is: `json`, `text`, `xml`, `html`, `javascript`.
    pub language: String,
    pub body: CodeEdit,
    pub graphql_variables: CodeEdit,
    pub pre: CodeEdit,
    pub post: CodeEdit,
    /// The Scripts section shows the post-response script.
    pub post_shown: bool,
    pub description: CodeEdit,
    /// The request as the collection has it, for what the tab does not show.
    base: Option<Request>,
    /// The names of the saved answers of the request.
    pub examples: Vec<String>,

    pub sending: Option<Sending>,
    pub outcome: Option<Outcome>,
    /// The saved answer shown instead of one that came back.
    pub example: Option<usize>,
    pub answer: Answer,
    pub pretty: bool,
    pub viewer: CodeEdit,
    pub sent_view: CodeEdit,
}

impl Tab {
    /// It has changes that closing it would lose. A request in no collection is closed without a question.
    pub fn unsaved(&self) -> bool {
        self.dirty && self.target != Target::Scratch
    }

    /// The key of one of the tab's fields.
    pub fn key(&self, name: &str) -> String {
        format!("t{}:{name}", self.id)
    }

    /// The key of a part of a row: `k`ey, `v`alue or `d`escription.
    pub fn cell(&self, row: u64, part: char) -> String {
        format!("t{}:r{row}:{part}", self.id)
    }

    pub fn rows(&self, table: Table) -> &Vec<Row> {
        match table {
            Table::Query => &self.query,
            Table::Path => &self.path,
            Table::Headers => &self.headers,
            Table::Urlencoded => &self.urlencoded,
            Table::Form => &self.form,
            Table::Variables => &self.variables,
        }
    }

    pub fn rows_mut(&mut self, table: Table) -> &mut Vec<Row> {
        match table {
            Table::Query => &mut self.query,
            Table::Path => &mut self.path,
            Table::Headers => &mut self.headers,
            Table::Urlencoded => &mut self.urlencoded,
            Table::Form => &mut self.form,
            Table::Variables => &mut self.variables,
        }
    }
}

fn row_of(id: u64, pair: Option<&Pair>) -> Row {
    Row { id, on: pair.is_none_or(|pair| !pair.disabled()), file: pair.is_some_and(|pair| pair.kind() == "file"), base: pair.cloned() }
}

/// Sets or unsets a variable in a collection's list of them.
fn set_pair(list: &mut Vec<Pair>, key: &str, value: Option<&str>) {
    match (list.iter().position(|pair| pair.key() == key), value) {
        (Some(index), Some(value)) => list[index].set("value", value),
        (Some(index), None) => drop(list.remove(index)),
        (None, Some(value)) => list.push(Pair::new(key, value)),
        (None, None) => {}
    }
}

/// What a script changed in a scope: the names set, with their values, and the names unset.
fn changes(before: &rest_engine::Vars, after: &rest_engine::Vars) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> =
        after.iter().filter(|(key, value)| before.get(*key) != Some(value)).map(|(key, value)| (key.clone(), Some(value.clone()))).collect();
    out.extend(before.keys().filter(|key| !after.contains_key(*key)).map(|key| (key.clone(), None)));
    out
}

fn events_scripts(events: Option<&Vec<Event>>, origin: &str, pre: &mut Vec<Script>, post: &mut Vec<Script>) {
    pre.push(Script { origin: origin.to_string(), source: postman_collection::script(events, "prerequest") });
    post.push(Script { origin: origin.to_string(), source: postman_collection::script(events, "test") });
}

impl Workspace {
    // Rows

    fn rows_from(&mut self, tab: u64, pairs: &[Pair], ghost: bool, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = Vec::with_capacity(pairs.len() + 1);
        for pair in pairs {
            let id = self.id();
            self.set_text(&format!("t{tab}:r{id}:k"), &pair.key(), cx);
            let value = if pair.kind() == "file" { pair.src() } else { pair.value() };
            self.set_text(&format!("t{tab}:r{id}:v"), &value, cx);
            self.set_text(&format!("t{tab}:r{id}:d"), &pair.description().replace('\n', " "), cx);
            rows.push(row_of(id, Some(pair)));
        }
        if ghost {
            rows.push(row_of(self.id(), None));
        }
        rows
    }

    /// The rows as the file writes them; one with neither key nor value is not written.
    fn pairs_of(&self, tab: &Tab, table: Table) -> Vec<Pair> {
        let mut out = Vec::new();
        for row in tab.rows(table) {
            let (key, value) = (self.raw_text(&tab.cell(row.id, 'k')), self.raw_text(&tab.cell(row.id, 'v')));
            if key.is_empty() && value.is_empty() {
                continue;
            }
            let mut pair = row.base.clone().unwrap_or_default();
            pair.set("key", &key);
            let description = self.raw_text(&tab.cell(row.id, 'd'));
            // A description of several lines is shown as one: it is written only when it was edited.
            if pair.description().replace('\n', " ") != description {
                pair.set_description(&description);
            }
            match table {
                Table::Form if row.file => {
                    pair.set("type", "file");
                    pair.set("src", &value);
                    pair.0.remove("value");
                }
                Table::Form => {
                    pair.set("type", "text");
                    pair.set("value", &value);
                    pair.0.remove("src");
                }
                _ => pair.set("value", &value),
            }
            match (table, tab.target) {
                // An environment says `enabled`, a collection `disabled`.
                (Table::Variables, Target::Environment { .. } | Target::Globals) => {
                    pair.0.insert("enabled".into(), row.on.into());
                    if !pair.0.contains_key("type") {
                        pair.set("type", "default");
                    }
                }
                _ => pair.set_disabled(!row.on),
            }
            out.push(pair);
        }
        out
    }

    /// The enabled rows of a table, as key and value.
    fn sent_rows(&self, tab: &Tab, table: Table) -> Vec<(String, String)> {
        tab.rows(table)
            .iter()
            .filter(|row| row.on)
            .map(|row| (self.raw_text(&tab.cell(row.id, 'k')), self.raw_text(&tab.cell(row.id, 'v'))))
            .filter(|(key, value)| !key.is_empty() || !value.is_empty())
            .collect()
    }

    /// A table always ends with an empty row to type a new one in.
    fn keep_ghost(&mut self, tab: u64, table: Table) {
        let id = self.next_id + 1;
        let Some(index) = self.tabs.iter().position(|t| t.id == tab) else { return };
        if table == Table::Path {
            return;
        }
        let needs = match self.tabs[index].rows(table).last() {
            Some(last) => {
                let t = &self.tabs[index];
                !self.raw_text(&t.cell(last.id, 'k')).is_empty() || !self.raw_text(&t.cell(last.id, 'v')).is_empty()
            }
            None => true,
        };
        if needs {
            self.next_id = id;
            self.tabs[index].rows_mut(table).push(row_of(id, None));
        }
    }

    pub fn remove_row(&mut self, tab: u64, table: Table, row: u64, cx: &mut Context<Self>) {
        let Some(t) = self.tab_by_id(tab) else { return };
        t.rows_mut(table).retain(|r| r.id != row);
        t.dirty = true;
        self.drop_fields(&format!("t{tab}:r{row}:"));
        self.keep_ghost(tab, table);
        if table == Table::Query {
            self.query_to_url(tab, cx);
        }
        cx.notify();
    }

    pub fn toggle_row(&mut self, tab: u64, table: Table, row: u64, cx: &mut Context<Self>) {
        let Some(t) = self.tab_by_id(tab) else { return };
        if let Some(r) = t.rows_mut(table).iter_mut().find(|r| r.id == row) {
            r.on = !r.on;
        }
        t.dirty = true;
        if table == Table::Query {
            self.query_to_url(tab, cx);
        }
        cx.notify();
    }

    /// A cell of a table was typed in.
    pub fn row_edited(&mut self, tab: u64, table: Table, cx: &mut Context<Self>) {
        if let Some(t) = self.tab_by_id(tab) {
            t.dirty = true;
        }
        self.keep_ghost(tab, table);
        if table == Table::Query {
            self.query_to_url(tab, cx);
        }
    }

    /// The query's table was edited: the address takes its enabled rows.
    fn query_to_url(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab) else { return };
        let key = t.key("url");
        let rows = self.sent_rows(t, Table::Query);
        let address = url::with_query(&self.raw_text(&key), &rows);
        self.set_text(&key, &address, cx);
    }

    /// The address was edited: the query's table and the path's variables follow it.
    pub fn url_edited(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == tab) else { return };
        let address = self.raw_text(&self.tabs[index].key("url"));
        // A pasted curl command becomes the request it would send.
        if address.trim_start().starts_with("curl ") {
            if let Some(request) = crate::curl::parse(&address) {
                self.fill_request(index, &request, cx);
                self.tabs[index].dirty = true;
                self.toast(Tone::Success, "The curl command was read into the request.", cx);
                return;
            }
        }
        self.tabs[index].dirty = true;
        let pairs = url::query_of(&address);
        // The enabled rows take the address's pairs in their order; the others stay as they are.
        let enabled: Vec<u64> = self.tabs[index]
            .query
            .iter()
            .filter(|row| row.on)
            .filter(|row| {
                let t = &self.tabs[index];
                !self.raw_text(&t.cell(row.id, 'k')).is_empty() || !self.raw_text(&t.cell(row.id, 'v')).is_empty()
            })
            .map(|row| row.id)
            .collect();
        for (at, (key, value)) in pairs.iter().enumerate() {
            let id = match enabled.get(at) {
                Some(id) => *id,
                None => {
                    let id = self.id();
                    let rows = &mut self.tabs[index].query;
                    // Before the empty row at the end.
                    let place = rows.len().saturating_sub(1);
                    rows.insert(place, row_of(id, None));
                    id
                }
            };
            for (part, text) in [('k', key), ('v', value)] {
                let cell = self.tabs[index].cell(id, part);
                if self.raw_text(&cell) != *text {
                    self.set_text(&cell, text, cx);
                }
            }
        }
        for id in enabled.iter().skip(pairs.len()) {
            self.tabs[index].query.retain(|row| row.id != *id);
            self.drop_fields(&format!("t{tab}:r{id}:"));
        }
        self.keep_ghost(tab, Table::Query);
        self.sync_path(index, cx);
    }

    /// The path's variables are the `:name` segments of the address.
    fn sync_path(&mut self, index: usize, cx: &mut Context<Self>) {
        let names = url::path_variables(&self.raw_text(&self.tabs[index].key("url")));
        let old: Vec<(u64, String)> =
            self.tabs[index].path.iter().map(|row| (row.id, self.raw_text(&self.tabs[index].cell(row.id, 'k')))).collect();
        if old.iter().map(|(_, name)| name).eq(names.iter()) {
            return;
        }
        let mut rows = Vec::new();
        let mut kept = std::mem::take(&mut self.tabs[index].path);
        for name in &names {
            match kept.iter().position(|row| old.iter().any(|(id, known)| *id == row.id && known == name)) {
                Some(at) => rows.push(kept.remove(at)),
                None => {
                    let id = self.id();
                    let cell = self.tabs[index].cell(id, 'k');
                    self.set_text(&cell, name, cx);
                    rows.push(row_of(id, None));
                }
            }
        }
        let tab = self.tabs[index].id;
        for gone in kept {
            self.drop_fields(&format!("t{tab}:r{}:", gone.id));
        }
        self.tabs[index].path = rows;
    }

    // Opening

    fn blank_tab(&mut self, target: Target, cx: &mut Context<Self>) -> Tab {
        let id = self.id();
        let focus = || cx.focus_handle().tab_index(0).tab_stop(true);
        Tab {
            id,
            target,
            dirty: false,
            section: Section::first(target),
            method: "GET".into(),
            query: Vec::new(),
            path: Vec::new(),
            headers: Vec::new(),
            urlencoded: Vec::new(),
            form: Vec::new(),
            variables: Vec::new(),
            auth: if matches!(target, Target::Collection { .. }) { "noauth".into() } else { "inherit".into() },
            auth_in: "header".into(),
            auth_base: None,
            cert: "inherit".into(),
            hosts: Vec::new(),
            body_mode: "none".into(),
            language: "json".into(),
            body: CodeEdit::new("", Syntax::Json, focus()),
            graphql_variables: CodeEdit::new("", Syntax::Json, focus()),
            pre: CodeEdit::new("", Syntax::Js, focus()),
            post: CodeEdit::new("", Syntax::Js, focus()),
            post_shown: false,
            description: CodeEdit::new("", Syntax::Plain, focus()),
            base: None,
            examples: Vec::new(),
            sending: None,
            outcome: None,
            example: None,
            answer: Answer::Body,
            pretty: true,
            viewer: CodeEdit::viewer("", Syntax::Plain, focus()),
            sent_view: CodeEdit::viewer("", Syntax::Http, focus()),
        }
    }

    fn fill_auth(&mut self, index: usize, auth: Option<&Auth>, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[index];
        let inherits = !matches!(tab.target, Target::Collection { .. });
        tab.auth_base = auth.cloned();
        tab.auth = match auth.map(Auth::kind) {
            None => if inherits { "inherit" } else { "noauth" }.to_string(),
            Some(kind) if kind.is_empty() => "noauth".into(),
            Some(kind) => kind,
        };
        let prefix = tab.key("auth:");
        let Some(auth) = auth else {
            // A tab that is filled again keeps nothing of the authorization it showed.
            tab.auth_in = "header".into();
            self.drop_fields(&prefix);
            return;
        };
        tab.auth_in = if auth.param("in") == "query" { "query".into() } else { "header".into() };
        for name in ["token", "username", "password", "key", "value"] {
            self.set_text(&format!("{prefix}{name}"), &auth.param(name), cx);
        }
    }

    fn auth_of(&self, tab: &Tab) -> Option<Auth> {
        let field = |name: &str| self.raw_text(&tab.key(&format!("auth:{name}")));
        let start = |kind: &str| tab.auth_base.clone().filter(|auth| auth.kind() == kind).unwrap_or_else(|| Auth::of(kind));
        match tab.auth.as_str() {
            "inherit" => None,
            // A collection without authorization has none in its file.
            "noauth" if matches!(tab.target, Target::Collection { .. }) && tab.auth_base.is_none() => None,
            "noauth" => Some(start("noauth")),
            "bearer" => {
                let mut auth = start("bearer");
                auth.set_param("token", &field("token"));
                Some(auth)
            }
            "basic" => {
                let mut auth = start("basic");
                auth.set_param("username", &field("username"));
                auth.set_param("password", &field("password"));
                Some(auth)
            }
            "apikey" => {
                let mut auth = start("apikey");
                auth.set_param("key", &field("key"));
                auth.set_param("value", &field("value"));
                auth.set_param("in", &tab.auth_in);
                Some(auth)
            }
            // A kind this app does not edit stays as the file has it.
            _ => tab.auth_base.clone(),
        }
    }

    fn fill_cert(&mut self, index: usize, certificate: Option<Certificate>, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[index];
        tab.cert = match &certificate {
            None => "inherit",
            Some(certificate) if certificate.none => "none",
            Some(_) => "own",
        }
        .to_string();
        let prefix = tab.key("cert:");
        let certificate = certificate.unwrap_or_default();
        for (name, value) in [("crt", &certificate.crt), ("key", &certificate.key), ("pfx", &certificate.pfx), ("passphrase", &certificate.passphrase)] {
            self.set_text(&format!("{prefix}{name}"), value, cx);
        }
    }

    /// The client certificate the tab shows; `None` when it is the parent's.
    fn cert_of(&self, tab: &Tab) -> Option<Certificate> {
        let field = |name: &str| self.raw_text(&tab.key(&format!("cert:{name}"))).trim().to_string();
        match tab.cert.as_str() {
            "none" => Some(Certificate { none: true, ..Default::default() }),
            "own" => {
                let own = Certificate { none: false, crt: field("crt"), key: field("key"), pfx: field("pfx"), passphrase: self.raw_text(&tab.key("cert:passphrase")) };
                // One that names no file is none of its own.
                (!own.crt.is_empty() || !own.key.is_empty() || !own.pfx.is_empty()).then_some(own)
            }
            _ => None,
        }
    }

    /// The client certificate a request of the tab goes with, when the tab names none itself:
    /// the nearest folder's or the collection's, and where it is from.
    pub fn cert_inherited(&self, target: Target) -> Option<(Certificate, String)> {
        let (Target::Request { coll, item } | Target::Folder { coll, item }) = target else { return None };
        let c = self.coll(coll)?;
        let folders = c.data.ancestors(item).unwrap_or_default();
        folders
            .iter()
            .rev()
            .find_map(|folder| Certificate::of(&folder.extra).map(|found| (found, format!("the folder {}", folder.name))))
            .or_else(|| Certificate::of(&c.data.extra).map(|found| (found, format!("the collection {}", c.data.info.name))))
    }

    /// The client certificates by host, their variables filled in.
    pub fn host_certificates(&self, scopes: &Scopes) -> Vec<HostCertificate> {
        self.settings
            .certificates
            .iter()
            .map(|entry| HostCertificate {
                host: scopes.fill(&entry.host),
                certificate: rest_engine::Certificate {
                    crt: scopes.fill(&entry.crt),
                    key: scopes.fill(&entry.key),
                    pfx: scopes.fill(&entry.pfx),
                    passphrase: scopes.fill(&entry.passphrase),
                },
            })
            .collect()
    }

    /// What a job is sent with: the certificate of the request, its folder or its collection,
    /// its variables filled in; without one, those by host.
    fn certificates_for(&self, own: Option<Certificate>, scopes: &Scopes) -> (Option<rest_engine::Certificate>, Vec<HostCertificate>) {
        match own {
            Some(own) if own.none => (None, Vec::new()),
            Some(own) => (
                Some(rest_engine::Certificate {
                    crt: scopes.fill(&own.crt),
                    key: scopes.fill(&own.key),
                    pfx: scopes.fill(&own.pfx),
                    passphrase: scopes.fill(&own.passphrase),
                }),
                Vec::new(),
            ),
            None => (None, self.host_certificates(scopes)),
        }
    }

    /// Puts a request into the tab's fields, tables and editors.
    fn fill_request(&mut self, index: usize, request: &Request, cx: &mut Context<Self>) {
        let id = self.tabs[index].id;
        self.drop_fields(&format!("t{id}:r"));
        self.set_text(&format!("t{id}:url"), &request.url.raw, cx);
        let list = |rows: Option<&Vec<Pair>>| rows.cloned().unwrap_or_default();
        // The query's table has the rows of the address, and those that are switched off.
        let mut query: Vec<Pair> = Vec::new();
        let stored = list(request.url.query.as_ref());
        for (key, value) in url::query_of(&request.url.raw) {
            let mut pair = stored.iter().find(|pair| !pair.disabled() && pair.key() == key).cloned().unwrap_or_default();
            pair.set("key", &key);
            pair.set("value", &value);
            query.push(pair);
        }
        query.extend(stored.iter().filter(|pair| pair.disabled()).cloned());
        let names = url::path_variables(&request.url.raw);
        let stored = list(request.url.variable.as_ref());
        let path: Vec<Pair> =
            names.iter().map(|name| stored.iter().find(|pair| pair.key() == *name).cloned().unwrap_or_else(|| Pair::new(name, ""))).collect();
        let body = request.body.clone().unwrap_or_default();
        let rows = [
            (Table::Query, query, true),
            (Table::Path, path, false),
            (Table::Headers, list(request.header.as_ref()), true),
            (Table::Urlencoded, list(body.urlencoded.as_ref()), true),
            (Table::Form, list(body.formdata.as_ref()), true),
        ];
        for (table, pairs, ghost) in rows {
            let made = self.rows_from(id, &pairs, ghost, cx);
            *self.tabs[index].rows_mut(table) = made;
        }
        self.set_text(&format!("t{id}:file"), &body.file_src(), cx);
        self.fill_auth(index, request.auth.as_ref(), cx);
        self.fill_cert(index, Certificate::of(&request.extra), cx);
        let tab = &mut self.tabs[index];
        tab.method = if request.method.trim().is_empty() { "GET".into() } else { request.method.trim().to_uppercase() };
        tab.body_mode = match body.mode.as_deref() {
            Some(mode @ ("raw" | "urlencoded" | "formdata" | "file" | "graphql")) if request.body.is_some() => mode.to_string(),
            _ => "none".into(),
        };
        tab.language = match body.language() {
            language if language.is_empty() => if json::looks_like(body.raw.as_deref().unwrap_or("")) { "json" } else { "text" }.to_string(),
            language => language,
        };
        tab.body.syntax = if tab.language == "json" { Syntax::Json } else if tab.language == "javascript" { Syntax::Js } else { Syntax::Plain };
        if tab.body_mode == "graphql" {
            tab.body.syntax = Syntax::Plain;
            tab.body.set(&body.graphql_part("query"));
            tab.graphql_variables.set(&body.graphql_part("variables"));
        } else {
            tab.body.set(body.raw.as_deref().unwrap_or(""));
        }
        tab.description.set(&postman_collection::description_text(request.description.as_ref()));
        tab.base = Some(request.clone());
    }

    /// The request the tab shows, as a collection writes it.
    pub fn request_of(&self, tab: &Tab) -> Request {
        let mut request = tab.base.clone().unwrap_or_default();
        request.method = tab.method.clone();
        // The address gives the query's enabled rows; the table gives what else they have.
        request.url.query = Some(self.pairs_of(tab, Table::Query));
        request.url.variable = Some(self.pairs_of(tab, Table::Path));
        request.url.update(&self.raw_text(&tab.key("url")));
        request.header = Some(self.pairs_of(tab, Table::Headers));
        request.auth = self.auth_of(tab);
        Certificate::put(self.cert_of(tab).as_ref(), &mut request.extra);
        request.body = match tab.body_mode.as_str() {
            "none" => None,
            mode => {
                let mut body = Body { extra: request.body.take().map(|body| body.extra).unwrap_or_default(), ..Default::default() };
                body.mode = Some(mode.to_string());
                match mode {
                    "raw" => {
                        body.raw = Some(tab.body.text());
                        body.set_language(&tab.language);
                    }
                    "urlencoded" => body.urlencoded = Some(self.pairs_of(tab, Table::Urlencoded)),
                    "formdata" => body.formdata = Some(self.pairs_of(tab, Table::Form)),
                    "file" => body.file = Some(serde_json::json!({ "src": self.text(&tab.key("file")) })),
                    _ => {
                        body.graphql = Some(serde_json::json!({ "query": tab.body.text(), "variables": tab.graphql_variables.text() }));
                    }
                }
                Some(body)
            }
        };
        set_description(&mut request.description, &tab.description.text());
        request
    }

    fn fill_scripts(&mut self, index: usize, events: Option<&Vec<Event>>) {
        let tab = &mut self.tabs[index];
        tab.pre.set(&postman_collection::script(events, "prerequest"));
        tab.post.set(&postman_collection::script(events, "test"));
    }

    /// Shows a tab that is open on `target`, if there is one.
    /// Where the section last looked at is kept: the collection and the item, 0 for the collection itself.
    fn view_key(target: Target) -> Option<(u64, u64)> {
        match target {
            Target::Request { coll, item } | Target::Folder { coll, item } => Some((coll, item)),
            Target::Collection { coll } => Some((coll, 0)),
            _ => None,
        }
    }

    /// Keeps the section the tab shows, for when what it shows is opened again.
    pub fn remember_view(&mut self, tab: u64) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab) else { return };
        let Some(key) = Self::view_key(tab.target) else { return };
        if tab.section == Section::first(tab.target) && !tab.post_shown {
            self.views.remove(&key);
        } else {
            self.views.insert(key, (tab.section, tab.post_shown));
        }
        self.save_tabs();
    }

    /// Shows a tab that was just opened at the section last looked at.
    fn recall_view(&mut self, index: usize) {
        let target = self.tabs[index].target;
        if let Some(&(section, post)) = Self::view_key(target).and_then(|key| self.views.get(&key)) {
            if section.fits(target) {
                self.tabs[index].section = section;
            }
            self.tabs[index].post_shown = post;
        }
    }

    fn show_open(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.tabs.iter().position(|tab| tab.target == target) {
            Some(index) => {
                self.activate(index, window, cx);
                true
            }
            None => false,
        }
    }

    fn push_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> usize {
        // A new tab opens beside the one that is shown.
        let index = if self.tabs.is_empty() { 0 } else { (self.active + 1).min(self.tabs.len()) };
        self.tabs.insert(index, tab);
        self.activate(index, window, cx);
        index
    }

    pub fn open_request(&mut self, coll: u64, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let target = Target::Request { coll, item };
        if self.show_open(target, window, cx) {
            return;
        }
        if self.coll(coll).and_then(|c| c.data.find(item)).is_none() {
            return;
        }
        let tab = self.blank_tab(target, cx);
        let index = self.push_tab(tab, window, cx);
        self.refill_tab(index, cx);
        self.recall_view(index);
        self.save_tabs();
    }

    /// A new request in no collection; `from` gives what it starts as.
    pub fn new_request(&mut self, from: Option<(&str, Request)>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.blank_tab(Target::Scratch, cx);
        let id = tab.id;
        let index = self.push_tab(tab, window, cx);
        let (name, request) = from.unwrap_or(("Untitled request", Request::new("GET", "")));
        self.set_text(&format!("t{id}:name"), name, cx);
        self.fill_request(index, &request, cx);
        self.tabs[index].base = None;
        self.focus_field(&format!("t{id}:url"), window, cx);
    }

    /// The settings of a collection (`item` 0) or of a folder: description, authorization, scripts, variables.
    pub fn open_settings(&mut self, coll: u64, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let target = if item == 0 { Target::Collection { coll } } else { Target::Folder { coll, item } };
        if self.show_open(target, window, cx) {
            return;
        }
        if !self.coll(coll).is_some_and(|c| item == 0 || c.data.find(item).is_some()) {
            return;
        }
        let tab = self.blank_tab(target, cx);
        let index = self.push_tab(tab, window, cx);
        self.refill_tab(index, cx);
        self.recall_view(index);
        self.save_tabs();
    }

    /// Shows in a tab what its collection or environment holds: when it is opened, and again
    /// when the file was changed by another program. What was typed in it is gone, and so is
    /// what it had for undoing. False when what it shows is no longer there.
    pub fn refill_tab(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let (id, target) = (self.tabs[index].id, self.tabs[index].target);
        match target {
            Target::Request { coll, item } => {
                let Some(found) = self.coll(coll).and_then(|c| c.data.find(item)) else { return false };
                let (name, request, events) = (found.name.clone(), found.request.clone().unwrap_or_default(), found.event.clone());
                let examples: Vec<String> =
                    found.response.iter().flatten().map(|example| example.name.clone().unwrap_or_else(|| "Example".into())).collect();
                self.set_text(&format!("t{id}:name"), &name, cx);
                self.fill_request(index, &request, cx);
                self.fill_scripts(index, events.as_ref());
                let tab = &mut self.tabs[index];
                // A saved answer that is shown may be another one now, or none.
                if tab.example.is_some() && tab.examples != examples {
                    tab.example = None;
                }
                tab.examples = examples;
            }
            Target::Folder { coll, .. } | Target::Collection { coll } => {
                let Some(c) = self.coll(coll) else { return false };
                let (name, description, auth, events, variables, certificate) = match target {
                    Target::Folder { item, .. } => match c.data.find(item) {
                        Some(folder) => (
                            folder.name.clone(),
                            folder.description.clone(),
                            folder.auth.clone(),
                            folder.event.clone(),
                            Vec::new(),
                            Certificate::of(&folder.extra),
                        ),
                        None => return false,
                    },
                    _ => (
                        c.data.info.name.clone(),
                        c.data.info.description.clone(),
                        c.data.auth.clone(),
                        c.data.event.clone(),
                        c.data.variable.clone().unwrap_or_default(),
                        Certificate::of(&c.data.extra),
                    ),
                };
                self.set_text(&format!("t{id}:name"), &name, cx);
                self.tabs[index].description.set(&postman_collection::description_text(description.as_ref()));
                self.fill_auth(index, auth.as_ref(), cx);
                self.fill_cert(index, certificate, cx);
                self.fill_scripts(index, events.as_ref());
                self.drop_fields(&format!("t{id}:r"));
                self.tabs[index].variables = self.rows_from(id, &variables, true, cx);
            }
            Target::Environment { .. } | Target::Globals => {
                let data = match target {
                    Target::Environment { env } => match self.environments.iter().find(|e| e.id == env) {
                        Some(found) => found.data.clone(),
                        None => return false,
                    },
                    _ => self.globals.clone(),
                };
                self.set_text(&format!("t{id}:name"), &data.name, cx);
                self.drop_fields(&format!("t{id}:r"));
                self.tabs[index].variables = self.rows_from(id, data.values.as_deref().unwrap_or_default(), true, cx);
            }
            Target::Scratch | Target::Certificates => return true,
        }
        self.tabs[index].dirty = false;
        true
    }

    /// An environment's variables; `None` for the globals.
    pub fn open_environment(&mut self, env: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let target = env.map_or(Target::Globals, |env| Target::Environment { env });
        if self.show_open(target, window, cx) {
            return;
        }
        if env.is_some_and(|env| !self.environments.iter().any(|e| e.id == env)) {
            return;
        }
        let tab = self.blank_tab(target, cx);
        let index = self.push_tab(tab, window, cx);
        self.refill_tab(index, cx);
    }

    /// The client certificates by host: the app's own, in its settings.
    pub fn open_certificates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_open(Target::Certificates, window, cx) {
            return;
        }
        let tab = self.blank_tab(Target::Certificates, cx);
        let id = tab.id;
        let index = self.push_tab(tab, window, cx);
        for entry in self.settings.certificates.clone() {
            let row = self.id();
            for (name, value) in [("host", &entry.host), ("crt", &entry.crt), ("key", &entry.key), ("pfx", &entry.pfx), ("passphrase", &entry.passphrase)] {
                self.set_text(&format!("t{id}:h{row}:{name}"), value, cx);
            }
            self.tabs[index].hosts.push(row);
        }
        if self.tabs[index].hosts.is_empty() {
            self.add_host_certificate(id, window, cx);
            self.tabs[index].dirty = false;
        }
    }

    pub fn add_host_certificate(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.id();
        self.edit_tab(tab, cx, |tab| tab.hosts.push(row));
        self.focus_field(&format!("t{tab}:h{row}:host"), window, cx);
    }

    pub fn remove_host_certificate(&mut self, tab: u64, row: u64, cx: &mut Context<Self>) {
        self.edit_tab(tab, cx, |tab| tab.hosts.retain(|known| *known != row));
        self.drop_fields(&format!("t{tab}:h{row}:"));
    }

    /// The rows of the tab of client certificates by host; one that says nothing is left out.
    fn host_certs_of(&self, tab: &Tab) -> Vec<HostCert> {
        tab.hosts
            .iter()
            .map(|row| {
                let field = |name: &str| self.raw_text(&tab.key(&format!("h{row}:{name}")));
                HostCert {
                    host: field("host").trim().to_string(),
                    crt: field("crt").trim().to_string(),
                    key: field("key").trim().to_string(),
                    pfx: field("pfx").trim().to_string(),
                    passphrase: field("passphrase"),
                }
            })
            .filter(|entry| *entry != HostCert::default())
            .collect()
    }

    /// The variables of an open tab that nobody edits are read again: a script changed them.
    fn refresh_variables(&mut self, target: Target, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.target == target && !tab.dirty) else { return };
        let pairs = match target {
            Target::Collection { coll } => self.coll(coll).and_then(|c| c.data.variable.clone()).unwrap_or_default(),
            Target::Environment { env } => {
                self.environments.iter().find(|e| e.id == env).and_then(|e| e.data.values.clone()).unwrap_or_default()
            }
            Target::Globals => self.globals.values.clone().unwrap_or_default(),
            _ => return,
        };
        let id = self.tabs[index].id;
        self.drop_fields(&format!("t{id}:r"));
        self.tabs[index].variables = self.rows_from(id, &pairs, true, cx);
    }

    // Saving

    /// The name typed in the tab; what it is called when that is empty.
    pub fn tab_name(&self, tab: &Tab) -> String {
        match self.text(&tab.key("name")) {
            name if name.is_empty() => match tab.target {
                Target::Globals => "Globals".into(),
                Target::Certificates => "Client certificates".into(),
                Target::Environment { .. } => "Untitled environment".into(),
                Target::Collection { .. } => "Untitled collection".into(),
                Target::Folder { .. } => "Untitled folder".into(),
                _ => "Untitled request".into(),
            },
            name => name,
        }
    }

    /// Writes what the tab shows into its collection or environment, and that to its file.
    pub fn save_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let tab = &self.tabs[index];
        let name = self.tab_name(tab);
        let (pre, post, description) = (tab.pre.text(), tab.post.text(), tab.description.text());
        let events = |slot: &mut Option<Vec<Event>>| {
            set_script(slot, "prerequest", &pre);
            set_script(slot, "test", &post);
        };
        let saved = match tab.target {
            Target::Scratch => {
                self.choose_collection_for(id, window, cx);
                return;
            }
            Target::Request { coll, item } => {
                let request = self.request_of(tab);
                let done = self.coll_mut(coll).and_then(|c| c.data.find_mut(item)).map(|found| {
                    found.name = name.clone();
                    found.request = Some(request.clone());
                    events(&mut found.event);
                });
                if done.is_some() {
                    self.tabs[index].base = Some(request);
                }
                done.ok_or("The request is no longer in its collection.").and_then(|()| self.write_collection(coll))
            }
            Target::Folder { coll, item } => {
                let (auth, certificate) = (self.auth_of(tab), self.cert_of(tab));
                let done = self.coll_mut(coll).and_then(|c| c.data.find_mut(item)).map(|folder| {
                    folder.name = name.clone();
                    set_description(&mut folder.description, &description);
                    folder.auth = auth;
                    Certificate::put(certificate.as_ref(), &mut folder.extra);
                    events(&mut folder.event);
                });
                done.ok_or("The folder is no longer in its collection.").and_then(|()| self.write_collection(coll))
            }
            Target::Collection { coll } => {
                let (auth, variables, certificate) = (self.auth_of(tab), self.pairs_of(tab, Table::Variables), self.cert_of(tab));
                let done = self.coll_mut(coll).map(|c| {
                    c.data.info.name = name.clone();
                    set_description(&mut c.data.info.description, &description);
                    c.data.auth = auth;
                    Certificate::put(certificate.as_ref(), &mut c.data.extra);
                    events(&mut c.data.event);
                    // A collection that never had variables gets no empty list of them.
                    c.data.variable = (!variables.is_empty() || c.data.variable.is_some()).then_some(variables);
                });
                done.ok_or("The collection is gone.").and_then(|()| self.write_collection(coll))
            }
            Target::Environment { env } => {
                let values = self.pairs_of(tab, Table::Variables);
                match self.environments.iter_mut().find(|e| e.id == env) {
                    Some(found) => {
                        found.data.name = name.clone();
                        found.data.values = Some(values);
                        crate::store::write(&found.path, &found.data.to_json()).map_err(|_| "The environment's file could not be written.")
                    }
                    None => Err("The environment is gone."),
                }
            }
            Target::Globals => {
                self.globals.values = Some(self.pairs_of(tab, Table::Variables));
                crate::store::write(&crate::store::globals_path(), &self.globals.to_json())
                    .map_err(|_| "The globals' file could not be written.")
            }
            Target::Certificates => {
                let entries = self.host_certs_of(tab);
                if entries.iter().any(|entry| entry.host.is_empty()) {
                    Err("A certificate has no host: say which host it is for, as api.example.com or *.example.com.")
                } else {
                    self.settings.certificates = entries;
                    self.settings.save();
                    Ok(())
                }
            }
        };
        match saved {
            Ok(()) => {
                self.tabs[index].dirty = false;
                self.tree_stale = true;
            }
            Err(error) => self.toast(Tone::Error, error, cx),
        }
        cx.notify();
    }

    /// A request in no collection is saved into one the person picks.
    fn choose_collection_for(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.collections.is_empty() {
            self.new_collection("My collection", cx);
        }
        let options: Vec<crate::widgets::Opt> =
            self.collections.iter().map(|c| crate::widgets::Opt::new(c.id.to_string(), c.data.info.name.clone())).collect();
        let at = window.mouse_position();
        self.open_menu(
            "save-into",
            options,
            320.,
            at,
            std::rc::Rc::new(move |this, option, window, cx| {
                let Ok(coll) = option.value.parse::<u64>() else { return };
                let Some(index) = this.tabs.iter().position(|t| t.id == tab) else { return };
                let name = this.tab_name(&this.tabs[index]);
                let item = this.id();
                let Some(c) = this.coll_mut(coll) else { return };
                let mut made = Item::request(&name, Request::new("GET", ""));
                made.uid = item;
                c.data.item.push(made);
                this.expanded.insert(coll);
                this.tabs[index].target = Target::Request { coll, item };
                this.save_tab(tab, window, cx);
                this.save_tabs();
            }),
            window,
            cx,
        );
        self.toast(Tone::Neutral, "Pick the collection to save the request into.", cx);
    }

    // Sending

    /// The variables a request of this collection sees.
    pub fn scopes(&self, coll: Option<u64>) -> Scopes {
        let enabled = |pairs: Option<&Vec<Pair>>| {
            pairs.into_iter().flatten().filter(|pair| !pair.disabled()).map(|pair| (pair.key(), pair.value())).collect()
        };
        Scopes {
            globals: self.globals.enabled().collect(),
            collection: coll.and_then(|coll| self.coll(coll)).map(|c| enabled(c.data.variable.as_ref())).unwrap_or_default(),
            environment: self.environment().map(|e| e.data.enabled().collect()).unwrap_or_default(),
            local: Default::default(),
        }
    }

    /// The authorization in effect for the tab's request, and the scripts around it.
    fn around(&self, tab: &Tab, request: &Request) -> (Option<Auth>, Vec<Script>, Vec<Script>, Option<Certificate>) {
        let (mut pre, mut post) = (Vec::new(), Vec::new());
        let mut auth = None;
        if let Target::Request { coll, item } = tab.target {
            if let Some(Coll { data, .. }) = self.coll(coll) {
                auth = data.auth.clone();
                events_scripts(data.event.as_ref(), "collection", &mut pre, &mut post);
                for folder in data.ancestors(item).unwrap_or_default() {
                    if folder.auth.is_some() {
                        auth = folder.auth.clone();
                    }
                    events_scripts(folder.event.as_ref(), &format!("folder {}", folder.name), &mut pre, &mut post);
                }
            }
        }
        if request.auth.is_some() {
            auth = request.auth.clone();
        }
        pre.push(Script { origin: "request".into(), source: tab.pre.text() });
        post.push(Script { origin: "request".into(), source: tab.post.text() });
        let certificate = Certificate::of(&request.extra).or_else(|| self.cert_inherited(tab.target).map(|(found, _)| found));
        (auth.filter(|auth| !matches!(auth.kind().as_str(), "" | "noauth")), pre, post, certificate)
    }

    pub fn send(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let tab = &self.tabs[index];
        if !tab.target.is_request() {
            return;
        }
        if tab.sending.is_some() {
            // The button is Cancel while a request is out.
            self.tabs[index].sending = None;
            self.console_line(Level::Warn, "The request was cancelled.");
            cx.notify();
            return;
        }
        let request = self.request_of(tab);
        if request.url.raw.trim().is_empty() {
            self.toast(Tone::Warning, "Type an address to send the request to.", cx);
            return;
        }
        let (auth, pre, post, certificate) = self.around(tab, &request);
        let coll = tab.target.coll();
        let before = self.scopes(coll);
        let name = self.tab_name(tab);
        let (certificate, host_certificates) = self.certificates_for(certificate, &before);
        let job = Job {
            name: name.clone(),
            request: request.clone(),
            auth,
            pre,
            post,
            scopes: before.clone(),
            options: Options {
                verify_tls: self.settings.verify_tls,
                follow_redirects: self.settings.follow_redirects,
                timeout: Duration::from_secs(self.settings.timeout),
                certificate,
                host_certificates,
            },
        };
        let logs: Arc<Mutex<Vec<Log>>> = Arc::default();
        let sink: rest_engine::Sink = {
            let logs = logs.clone();
            Arc::new(move |log| logs.lock().unwrap_or_else(|e| e.into_inner()).push(log))
        };
        let work = Tokio::spawn(cx, rest_engine::run(job, self.clients.clone(), sink));
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let outcome = result.unwrap_or_else(|error| Outcome { error: Some(format!("The request was stopped: {error}")), scopes: before.clone(), ..Default::default() });
                this.sent(id, coll, name, request, before, outcome, cx);
            });
        });
        self.tabs[index].sending = Some(Sending { started: Instant::now(), logs, _task: task });
        self.tabs[index].example = None;
        cx.notify();
    }

    /// Moves what a running request told the console onto it.
    pub fn drain_logs(&mut self) -> bool {
        let pending: Vec<Log> = self
            .tabs
            .iter()
            .filter_map(|tab| tab.sending.as_ref())
            .flat_map(|sending| std::mem::take(&mut *sending.logs.lock().unwrap_or_else(|e| e.into_inner())))
            .collect();
        let any = !pending.is_empty();
        pending.into_iter().for_each(|log| self.console_log(log));
        any
    }

    /// A request came back, or did not.
    fn sent(&mut self, id: u64, coll: Option<u64>, name: String, request: Request, before: Scopes, outcome: Outcome, cx: &mut Context<Self>) {
        self.drain_logs();
        if let Some(error) = outcome.error.as_ref().filter(|_| outcome.sent.is_none()) {
            self.console_line(Level::Error, error);
        }
        for test in &outcome.tests {
            let line = match (test.skipped, test.passed) {
                (true, _) => format!("  skipped  {}", test.name),
                (_, true) => format!("  passed   {}", test.name),
                _ => format!("  FAILED   {}: {}", test.name, test.error),
            };
            self.console_line(if test.passed { Level::Log } else { Level::Error }, &line);
        }
        self.apply_scopes(coll, &before, &outcome.scopes, cx);
        self.history.insert(
            0,
            Past {
                at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
                name,
                url: outcome.sent.as_ref().map_or_else(|| request.url.raw.clone(), |sent| sent.url.clone()),
                code: outcome.response.as_ref().map_or(0, |response| response.code),
                ms: outcome.response.as_ref().map_or(0, |response| response.time.as_millis() as u64),
                request,
            },
        );
        crate::store::save_history(&mut self.history);
        if let Some(tab) = self.tab_by_id(id) {
            tab.sending = None;
            // The tests are what there is to see when one failed; otherwise the body.
            if outcome.tests.iter().any(|test| !test.passed) {
                tab.answer = Answer::Tests;
            } else if tab.answer == Answer::Tests && outcome.tests.is_empty() {
                tab.answer = Answer::Body;
            }
            tab.outcome = Some(outcome);
            tab.example = None;
        }
        self.show_answer(id);
        cx.notify();
    }

    /// Fills the answer's viewers from what the tab has: the outcome, or a saved example.
    pub fn show_answer(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let tab = &self.tabs[index];
        let (text, media, sent) = match (tab.example, &tab.outcome, tab.target) {
            (Some(example), _, Target::Request { coll, item }) => {
                let found = self.coll(coll).and_then(|c| c.data.find(item)).and_then(|i| i.response.as_ref()).and_then(|list| list.get(example));
                let Some(found) = found else { return };
                let media = found.header.iter().flatten().find(|h| h.key().eq_ignore_ascii_case("content-type")).map(|h| h.value()).unwrap_or_default();
                let sent = found.original_request.as_ref().map(|request| {
                    let mut lines = vec![format!("{} {}", request.method, request.url.raw)];
                    lines.extend(request.header.iter().flatten().map(|h| format!("{}: {}", h.key(), h.value())));
                    lines.join("\n")
                });
                (found.body_text(), media, sent.unwrap_or_default())
            }
            (_, Some(outcome), _) => {
                let sent = outcome.sent.as_ref().map(|sent| {
                    let mut lines = vec![format!("{} {}", sent.method, sent.url)];
                    if !sent.certificate.is_empty() {
                        lines.push(format!("(client certificate: {})", sent.certificate));
                    }
                    lines.extend(sent.headers.iter().map(|(key, value)| format!("{key}: {value}")));
                    if !sent.body.is_empty() {
                        lines.push(String::new());
                        lines.push(sent.body.clone());
                    }
                    lines.join("\n")
                });
                match &outcome.response {
                    Some(response) => {
                        let text = if json::is_text(&response.body) {
                            response.text()
                        } else {
                            format!("A body of {} bytes that is not text ({}).\nSave it to a file to open it.", response.body.len(), response.media_type())
                        };
                        (text, response.media_type(), sent.unwrap_or_default())
                    }
                    None => (String::new(), String::new(), sent.unwrap_or_default()),
                }
            }
            _ => return,
        };
        let pretty = self.tabs[index].pretty;
        let formatted = if pretty && (media.contains("json") || json::looks_like(&text)) { json::pretty(&text) } else { None };
        let tab = &mut self.tabs[index];
        tab.viewer.syntax = if formatted.is_some() || media.contains("json") { Syntax::Json } else { Syntax::Plain };
        tab.viewer.set(formatted.as_deref().unwrap_or(&text));
        tab.sent_view.set(&sent);
    }

    /// What the scripts set and unset goes where it belongs: the environment in use, the
    /// collection's variables, the globals; each to its file.
    fn apply_scopes(&mut self, coll: Option<u64>, before: &Scopes, after: &Scopes, cx: &mut Context<Self>) {
        let environment = changes(&before.environment, &after.environment);
        if !environment.is_empty() {
            let file = self.settings.environment.clone();
            match self.environments.iter_mut().find(|e| crate::app::file_name(&e.path) == file) {
                Some(env) => {
                    for (key, value) in &environment {
                        match value {
                            Some(value) => env.data.set(key, value),
                            None => env.data.unset(key),
                        }
                    }
                    let (path, text, id) = (env.path.clone(), env.data.to_json(), env.id);
                    if let Err(error) = crate::store::write(&path, &text) {
                        self.toast(Tone::Error, error, cx);
                    }
                    self.refresh_variables(Target::Environment { env: id }, cx);
                }
                None => self.toast(
                    Tone::Warning,
                    format!(
                        "A script set {} in the environment, but no environment is chosen: the value is not kept.",
                        environment.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>().join(", ")
                    ),
                    cx,
                ),
            }
        }
        let collection = changes(&before.collection, &after.collection);
        if let (false, Some(coll)) = (collection.is_empty(), coll) {
            if let Some(c) = self.coll_mut(coll) {
                let list = c.data.variable.get_or_insert_with(Vec::new);
                collection.iter().for_each(|(key, value)| set_pair(list, key, value.as_deref()));
            }
            if let Err(error) = self.write_collection(coll) {
                self.toast(Tone::Error, error, cx);
            }
            self.refresh_variables(Target::Collection { coll }, cx);
        }
        let globals = changes(&before.globals, &after.globals);
        if !globals.is_empty() {
            for (key, value) in &globals {
                match value {
                    Some(value) => self.globals.set(key, value),
                    None => self.globals.unset(key),
                }
            }
            if let Err(error) = crate::store::write(&crate::store::globals_path(), &self.globals.to_json()) {
                self.toast(Tone::Error, error, cx);
            }
            self.refresh_variables(Target::Globals, cx);
        }
    }

    /// The request as a curl command, with the variables that have values filled in.
    pub fn curl_of(&self, id: u64) -> Option<String> {
        let tab = self.tabs.iter().find(|t| t.id == id)?;
        let request = self.request_of(tab);
        let (auth, _, _, certificate) = self.around(tab, &request);
        let scopes = self.scopes(tab.target.coll());
        let (own, by_host) = self.certificates_for(certificate, &scopes);
        let certificate = own.or_else(|| rest_engine::host_certificate(&by_host, &scopes.fill(&request.url.raw)).map(|entry| entry.certificate.clone()));
        Some(crate::curl::write(&request, auth.as_ref(), certificate.as_ref(), &scopes))
    }

    /// Makes the tab's body tidy JSON, if it is JSON.
    pub fn beautify(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_by_id(id) else { return };
        match json::pretty(&tab.body.text()) {
            Some(text) => {
                tab.body.select_all();
                tab.body.insert(&text);
                tab.dirty = true;
            }
            None => self.toast(Tone::Warning, "The body is not JSON: nothing was changed.", cx),
        }
        cx.notify();
    }

    /// A new environment, or one brought from elsewhere, under a file of its own.
    pub fn new_environment(&mut self, name: &str, from: Option<Environment>) -> u64 {
        let mut data = from.unwrap_or_else(|| Environment::new(name));
        data.name = name.to_string();
        let path = crate::store::environment_path(name);
        let _ = crate::store::write(&path, &data.to_json());
        let id = self.id();
        self.environments.push(crate::app::Env { id, path, data });
        id
    }

    /// Runs `f` on the tab with this id, marking it edited.
    pub fn edit_tab(&mut self, id: u64, cx: &mut Context<Self>, f: impl FnOnce(&mut Tab)) {
        if let Some(tab) = self.tab_by_id(id) {
            f(tab);
            tab.dirty = true;
        }
        cx.notify();
    }
}

/// A click that marks a tab as edited: what an editor's `on_edit` is.
pub fn dirty(id: u64) -> crate::app::Run {
    run(move |this, _, _| {
        if let Some(tab) = this.tab_by_id(id) {
            tab.dirty = true;
        }
    })
}
