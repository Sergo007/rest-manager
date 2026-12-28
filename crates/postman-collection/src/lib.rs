//! Postman's files, read and written as they are: collections (schema v2.0 and v2.1) and
//! environments. What a file holds and this crate does not name is kept (`extra`) and written
//! back, so a collection that went through here still opens in Postman.
//!
//! No network and no UI: [`Collection`] and [`Environment`] are the files, [`url`] splits and
//! joins a request's address, [`vars`] fills `{{variables}}` in.

pub mod url;
pub mod vars;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

pub const SCHEMA_V21: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

type Extra = Map<String, Value>;

/// A JSON value as the text a person would type for it: a string as it is, anything else as JSON.
pub fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A description: a string, or `{ "content": "…", "type": "text/markdown" }`.
pub fn description_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Object(map)) => map.get("content").map(text_of).unwrap_or_default(),
        Some(other) => text_of(other),
        None => String::new(),
    }
}

/// Sets a description, keeping the form it had; an empty one is taken out.
pub fn set_description(slot: &mut Option<Value>, text: &str) {
    if text.is_empty() {
        *slot = None;
        return;
    }
    match slot {
        Some(Value::Object(map)) => {
            map.insert("content".into(), Value::String(text.into()));
        }
        _ => *slot = Some(Value::String(text.into())),
    }
}

// Rows

/// A row of a table: a header, a query parameter, a form field, a variable. Kept as the object
/// the file has, whatever else it holds (`type`, `src`, `id`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pair(pub Map<String, Value>);

impl Pair {
    pub fn new(key: &str, value: &str) -> Self {
        let mut map = Map::new();
        map.insert("key".into(), Value::String(key.into()));
        map.insert("value".into(), Value::String(value.into()));
        Pair(map)
    }

    fn get(&self, name: &str) -> String {
        self.0.get(name).map(text_of).unwrap_or_default()
    }

    pub fn key(&self) -> String {
        self.get("key")
    }

    pub fn value(&self) -> String {
        self.get("value")
    }

    pub fn description(&self) -> String {
        description_text(self.0.get("description"))
    }

    /// `text` or `file` for a form field; `string`, `secret`… for a variable.
    pub fn kind(&self) -> String {
        self.get("type")
    }

    /// The file of a form field of kind `file`: its first one when several are named.
    pub fn src(&self) -> String {
        match self.0.get("src") {
            Some(Value::Array(list)) => list.first().map(text_of).unwrap_or_default(),
            Some(other) => text_of(other),
            None => String::new(),
        }
    }

    /// A row that is not sent: `disabled: true`, or in an environment `enabled: false`.
    pub fn disabled(&self) -> bool {
        self.0.get("disabled").and_then(Value::as_bool).unwrap_or(false)
            || self.0.get("enabled").and_then(Value::as_bool).is_some_and(|enabled| !enabled)
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.0.insert(name.into(), Value::String(value.into()));
    }

    pub fn set_description(&mut self, text: &str) {
        let mut slot = self.0.remove("description");
        set_description(&mut slot, text);
        if let Some(value) = slot {
            self.0.insert("description".into(), value);
        }
    }

    /// Marks the row as sent or not, the way a collection writes it (`disabled`).
    pub fn set_disabled(&mut self, disabled: bool) {
        if disabled {
            self.0.insert("disabled".into(), Value::Bool(true));
        } else {
            self.0.remove("disabled");
        }
    }
}

/// Rows from what a file has for them: an array of objects, an array of `"Key: Value"` strings,
/// one such string with a line for each (v1), or nothing.
fn pairs<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<Pair>>, D::Error> {
    let line = |line: &str| {
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        Pair::new(key.trim(), value.trim())
    };
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => None,
        Value::String(text) => Some(text.lines().filter(|l| !l.trim().is_empty()).map(line).collect()),
        Value::Array(list) => Some(
            list.into_iter()
                .filter_map(|entry| match entry {
                    Value::Object(map) => Some(Pair(map)),
                    Value::String(text) => Some(line(&text)),
                    _ => None,
                })
                .collect(),
        ),
        // v2.0 writes some tables as an object of key to value.
        Value::Object(map) => Some(map.iter().map(|(key, value)| Pair::new(key, &text_of(value))).collect()),
        _ => None,
    })
}

// Authorization

/// How a request signs itself: `{ "type": "bearer", "bearer": [{ "key": "token", "value": "…" }] }`.
/// v2.0 writes the parameters as an object instead of rows; both are read, and written as they came.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Auth(pub Map<String, Value>);

impl Auth {
    pub fn of(kind: &str) -> Self {
        let mut map = Map::new();
        map.insert("type".into(), Value::String(kind.into()));
        Auth(map)
    }

    /// `noauth`, `bearer`, `basic`, `apikey`, `oauth2`…
    pub fn kind(&self) -> String {
        self.0.get("type").map(text_of).unwrap_or_default()
    }

    /// A parameter of the auth's own kind: `token`, `username`, `key`…
    pub fn param(&self, name: &str) -> String {
        match self.0.get(&self.kind()) {
            Some(Value::Array(rows)) => rows
                .iter()
                .find(|row| row.get("key").and_then(Value::as_str) == Some(name))
                .and_then(|row| row.get("value"))
                .map(text_of)
                .unwrap_or_default(),
            Some(Value::Object(map)) => map.get(name).map(text_of).unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub fn set_param(&mut self, name: &str, value: &str) {
        let kind = self.kind();
        let slot = self.0.entry(kind).or_insert_with(|| Value::Array(Vec::new()));
        match slot {
            Value::Object(map) => {
                map.insert(name.into(), Value::String(value.into()));
            }
            Value::Array(rows) => {
                match rows.iter_mut().find(|row| row.get("key").and_then(Value::as_str) == Some(name)) {
                    Some(Value::Object(row)) => {
                        row.insert("value".into(), Value::String(value.into()));
                    }
                    _ => rows.push(serde_json::json!({ "key": name, "value": value, "type": "string" })),
                }
            }
            other => *other = serde_json::json!([{ "key": name, "value": value, "type": "string" }]),
        }
    }
}

// Client certificates

/// The client certificate a request, a folder or a collection is sent with, under `certificate`
/// as Postman's schema writes one: `{ "cert": { "src": "…" }, "key": { "src": "…" },
/// "pfx": { "src": "…" }, "passphrase": "…" }`. Postman's own app keeps its certificates by
/// host in its settings and takes no notice of this one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Certificate {
    /// None is used, whatever the parent has: `{ "disabled": true }`.
    pub none: bool,
    pub crt: String,
    pub key: String,
    pub pfx: String,
    pub passphrase: String,
}

impl Certificate {
    /// The certificate among what a request, a folder or a collection holds besides what is
    /// named; `None` when it has none of its own and its parent's is used.
    pub fn of(extra: &Map<String, Value>) -> Option<Self> {
        let held = extra.get("certificate")?.as_object()?;
        let src = |name: &str| match held.get(name) {
            Some(Value::Object(file)) => file.get("src").map(text_of).unwrap_or_default(),
            Some(other) => text_of(other),
            None => String::new(),
        };
        let found = Certificate {
            none: held.get("disabled").and_then(Value::as_bool).unwrap_or(false),
            crt: src("cert"),
            key: src("key"),
            pfx: src("pfx"),
            passphrase: held.get("passphrase").map(text_of).unwrap_or_default(),
        };
        (found.none || !found.crt.is_empty() || !found.key.is_empty() || !found.pfx.is_empty()).then_some(found)
    }

    /// Writes the certificate there, or takes it out. What else the file had with it (`name`,
    /// `matches`) is kept.
    pub fn put(certificate: Option<&Self>, extra: &mut Map<String, Value>) {
        let Some(certificate) = certificate else {
            extra.remove("certificate");
            return;
        };
        let mut held = match extra.remove("certificate") {
            Some(Value::Object(held)) => held,
            _ => Map::new(),
        };
        if certificate.none {
            held.insert("disabled".into(), Value::Bool(true));
        } else {
            held.remove("disabled");
        }
        for (name, path) in [("cert", &certificate.crt), ("key", &certificate.key), ("pfx", &certificate.pfx)] {
            if path.is_empty() {
                held.remove(name);
            } else {
                held.insert(name.into(), serde_json::json!({ "src": path }));
            }
        }
        if certificate.passphrase.is_empty() {
            held.remove("passphrase");
        } else {
            held.insert("passphrase".into(), Value::String(certificate.passphrase.clone()));
        }
        extra.insert("certificate".into(), Value::Object(held));
    }
}

// Scripts

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// `prerequest` or `test`.
    #[serde(default)]
    pub listen: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<Script>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Script {
    /// The source, a line an entry.
    #[serde(default, deserialize_with = "lines")]
    pub exec: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn lines<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) => text.split('\n').map(str::to_string).collect(),
        Value::Array(list) => list.iter().map(text_of).collect(),
        _ => Vec::new(),
    })
}

/// The source of the script that listens to `listen` among `events`.
pub fn script(events: Option<&Vec<Event>>, listen: &str) -> String {
    events
        .into_iter()
        .flatten()
        .find(|event| event.listen == listen)
        .and_then(|event| event.script.as_ref())
        .map(|script| script.exec.join("\n"))
        .unwrap_or_default()
}

/// Sets the script that listens to `listen`. An empty one that was never there is not added.
pub fn set_script(events: &mut Option<Vec<Event>>, listen: &str, source: &str) {
    let exec: Vec<String> = source.split('\n').map(str::to_string).collect();
    let list = events.get_or_insert_with(Vec::new);
    match list.iter_mut().find(|event| event.listen == listen) {
        Some(event) => match &mut event.script {
            Some(script) => script.exec = exec,
            None => event.script = Some(Script { exec, extra: type_javascript() }),
        },
        None if source.trim().is_empty() => {}
        None => list.push(Event {
            listen: listen.into(),
            script: Some(Script { exec, extra: type_javascript() }),
            extra: Extra::new(),
        }),
    }
    if list.is_empty() {
        *events = None;
    }
}

fn type_javascript() -> Extra {
    let mut extra = Extra::new();
    extra.insert("type".into(), Value::String("text/javascript".into()));
    extra
}

// Requests

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Url {
    /// The address as typed, with its `{{variables}}`, `:path` variables and query.
    #[serde(default)]
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "parts")]
    pub host: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "parts")]
    pub path: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "pairs")]
    pub query: Option<Vec<Pair>>,
    /// The values of the path's `:name` segments.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "pairs")]
    pub variable: Option<Vec<Pair>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `host` and `path`: an array of parts, or one string (v2.0).
fn parts<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<String>>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => None,
        Value::String(text) => Some(vec![text]),
        Value::Array(list) => Some(list.iter().map(text_of).collect()),
        other => Some(vec![text_of(&other)]),
    })
}

/// A URL that is only a string in the file.
fn url<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Url, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::String(raw) => Ok(Url::parse(&raw)),
        Value::Null => Ok(Url::default()),
        other => serde_json::from_value(other).map_err(serde::de::Error::custom),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// `raw`, `urlencoded`, `formdata`, `file`, `graphql`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "pairs")]
    pub urlencoded: Option<Vec<Pair>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "pairs")]
    pub formdata: Option<Vec<Pair>>,
    /// `{ "src": "/path" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Value>,
    /// `{ "query": "…", "variables": "…" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphql: Option<Value>,
    /// `{ "raw": { "language": "json" } }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Body {
    /// The language of a raw body: `json`, `text`, `xml`, `html`, `javascript`.
    pub fn language(&self) -> String {
        self.options
            .as_ref()
            .and_then(|options| options.pointer("/raw/language"))
            .map(text_of)
            .unwrap_or_default()
    }

    pub fn set_language(&mut self, language: &str) {
        self.options = Some(serde_json::json!({ "raw": { "language": language } }));
    }

    pub fn file_src(&self) -> String {
        self.file.as_ref().and_then(|file| file.get("src")).map(text_of).unwrap_or_default()
    }

    pub fn graphql_part(&self, name: &str) -> String {
        self.graphql.as_ref().and_then(|graphql| graphql.get(name)).map(text_of).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    #[serde(default = "get")]
    pub method: String,
    #[serde(default, deserialize_with = "pairs")]
    pub header: Option<Vec<Pair>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    #[serde(default, deserialize_with = "url")]
    pub url: Url,
    /// Absent: the folder's, then the collection's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn get() -> String {
    "GET".into()
}

impl Request {
    pub fn new(method: &str, raw_url: &str) -> Self {
        Request { method: method.into(), header: Some(Vec::new()), url: Url::parse(raw_url), ..Default::default() }
    }
}

/// A request that is only its URL in the file.
fn request<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Request>, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(None),
        Value::String(raw) => Ok(Some(Request::new("GET", &raw))),
        other => serde_json::from_value(other).map(Some).map_err(serde::de::Error::custom),
    }
}

/// A saved answer of a request: an example.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Response {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, rename = "originalRequest", skip_serializing_if = "Option::is_none", deserialize_with = "request")]
    pub original_request: Option<Request>,
    /// The reason: `OK`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<u16>,
    #[serde(default, deserialize_with = "pairs")]
    pub header: Option<Vec<Pair>>,
    /// The body's text; `null` in the file for an answer without one.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub body: Option<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A field that is there, `null` included, so that it is written back as it was.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

impl Response {
    pub fn body_text(&self) -> String {
        self.body.as_ref().map(text_of).unwrap_or_default()
    }
}

// The tree

/// A request or a folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    /// A folder's content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<Vec<Item>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Vec<Event>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "request")]
    pub request: Option<Request>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Vec<Response>>,
    /// A folder's authorization, for the requests in it that have none of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(flatten)]
    pub extra: Extra,
    /// A handle for the program that holds the tree; not in the file. See [`Collection::number`].
    #[serde(skip)]
    pub uid: u64,
}

impl Item {
    pub fn is_folder(&self) -> bool {
        self.item.is_some()
    }

    pub fn folder(name: &str) -> Self {
        Item { name: name.into(), item: Some(Vec::new()), ..Default::default() }
    }

    pub fn request(name: &str, request: Request) -> Self {
        Item { name: name.into(), request: Some(request), response: Some(Vec::new()), ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    #[serde(default, rename = "_postman_id", skip_serializing_if = "Option::is_none")]
    pub postman_id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default)]
    pub schema: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub info: Info,
    #[serde(default)]
    pub item: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Vec<Event>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "pairs")]
    pub variable: Option<Vec<Pair>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What a file is not, said for the person who chose it.
#[derive(Debug)]
pub struct NotPostman(pub String);

impl std::fmt::Display for NotPostman {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotPostman {}

impl Collection {
    pub fn new(name: &str) -> Self {
        Collection {
            info: Info { name: name.into(), schema: SCHEMA_V21.into(), ..Default::default() },
            ..Default::default()
        }
    }

    /// Reads an exported collection: v2.1, v2.0, or one wrapped as `{ "collection": {…} }`
    /// (what Postman's API returns).
    pub fn from_json(text: &str) -> Result<Self, NotPostman> {
        let mut value: Value = serde_json::from_str(text).map_err(|e| NotPostman(format!("Not JSON: {e}")))?;
        if let Some(inner) = value.get_mut("collection").filter(|inner| inner.get("info").is_some()) {
            value = inner.take();
        }
        if value.get("info").is_none() || value.get("item").is_none() {
            let hint = if value.get("requests").is_some() {
                "a collection of schema v1; export it from Postman as v2.1"
            } else {
                "no `info` and `item`"
            };
            return Err(NotPostman(format!("Not a Postman collection: {hint}.")));
        }
        serde_json::from_value(value).map_err(|e| NotPostman(format!("Not a Postman collection: {e}")))
    }

    pub fn to_json(&self) -> String {
        to_tabbed_json(self)
    }

    /// Gives every item a `uid` of its own, counting on from `next`.
    pub fn number(&mut self, next: &mut u64) {
        fn walk(items: &mut [Item], next: &mut u64) {
            for item in items {
                *next += 1;
                item.uid = *next;
                if let Some(children) = &mut item.item {
                    walk(children, next);
                }
            }
        }
        walk(&mut self.item, next);
    }

    pub fn find(&self, uid: u64) -> Option<&Item> {
        fn walk(items: &[Item], uid: u64) -> Option<&Item> {
            items.iter().find_map(|item| {
                if item.uid == uid { Some(item) } else { item.item.as_deref().and_then(|children| walk(children, uid)) }
            })
        }
        walk(&self.item, uid)
    }

    pub fn find_mut(&mut self, uid: u64) -> Option<&mut Item> {
        fn walk(items: &mut [Item], uid: u64) -> Option<&mut Item> {
            for item in items {
                if item.uid == uid {
                    return Some(item);
                }
                if let Some(found) = item.item.as_deref_mut().and_then(|children| walk(children, uid)) {
                    return Some(found);
                }
            }
            None
        }
        walk(&mut self.item, uid)
    }

    /// The folders that hold the item, outermost first; `None` when it is not in the tree.
    pub fn ancestors(&self, uid: u64) -> Option<Vec<&Item>> {
        fn walk<'a>(items: &'a [Item], uid: u64, trail: &mut Vec<&'a Item>) -> bool {
            for item in items {
                if item.uid == uid {
                    return true;
                }
                if let Some(children) = &item.item {
                    trail.push(item);
                    if walk(children, uid, trail) {
                        return true;
                    }
                    trail.pop();
                }
            }
            false
        }
        let mut trail = Vec::new();
        walk(&self.item, uid, &mut trail).then_some(trail)
    }

    /// The list an item is in (the collection's own, or a folder's) and its place there.
    pub fn place_mut(&mut self, uid: u64) -> Option<(&mut Vec<Item>, usize)> {
        fn walk(items: &mut Vec<Item>, uid: u64) -> Option<(&mut Vec<Item>, usize)> {
            if let Some(index) = items.iter().position(|item| item.uid == uid) {
                return Some((items, index));
            }
            for item in items.iter_mut() {
                if let Some(found) = item.item.as_mut().and_then(|children| walk(children, uid)) {
                    return Some(found);
                }
            }
            None
        }
        walk(&mut self.item, uid)
    }

    /// Every request, with the names of the folders that hold it.
    pub fn requests(&self) -> Vec<(Vec<&str>, &Item)> {
        fn walk<'a>(items: &'a [Item], trail: &mut Vec<&'a str>, out: &mut Vec<(Vec<&'a str>, &'a Item)>) {
            for item in items {
                match &item.item {
                    Some(children) => {
                        trail.push(&item.name);
                        walk(children, trail, out);
                        trail.pop();
                    }
                    None => out.push((trail.clone(), item)),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.item, &mut Vec::new(), &mut out);
        out
    }
}

// Environments

/// An environment, or the globals: `{ "name": "…", "values": [{ "key", "value", "enabled" }] }`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "pairs")]
    pub values: Option<Vec<Pair>>,
    /// `environment` or `globals`.
    #[serde(default, rename = "_postman_variable_scope", skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Environment {
    pub fn new(name: &str) -> Self {
        Environment {
            name: name.into(),
            values: Some(Vec::new()),
            scope: Some("environment".into()),
            ..Default::default()
        }
    }

    pub fn from_json(text: &str) -> Result<Self, NotPostman> {
        let mut value: Value = serde_json::from_str(text).map_err(|e| NotPostman(format!("Not JSON: {e}")))?;
        if let Some(inner) = value.get_mut("environment").filter(|inner| inner.get("values").is_some()) {
            value = inner.take();
        }
        if !value.get("values").is_some_and(Value::is_array) {
            return Err(NotPostman("Not a Postman environment: no `values`.".into()));
        }
        serde_json::from_value(value).map_err(|e| NotPostman(format!("Not a Postman environment: {e}")))
    }

    pub fn to_json(&self) -> String {
        to_tabbed_json(self)
    }

    pub fn is_globals(&self) -> bool {
        self.scope.as_deref() == Some("globals")
    }

    /// The enabled variables, a later one of the same name over an earlier.
    pub fn enabled(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.values.iter().flatten().filter(|pair| !pair.disabled()).map(|pair| (pair.key(), pair.value()))
    }

    /// Sets a variable where it is, or adds it.
    pub fn set(&mut self, key: &str, value: &str) {
        let values = self.values.get_or_insert_with(Vec::new);
        match values.iter_mut().find(|pair| pair.key() == key) {
            Some(pair) => pair.set("value", value),
            None => {
                let mut pair = Pair::new(key, value);
                pair.0.insert("type".into(), Value::String("default".into()));
                pair.0.insert("enabled".into(), Value::Bool(true));
                values.push(pair);
            }
        }
    }

    pub fn unset(&mut self, key: &str) {
        if let Some(values) = &mut self.values {
            values.retain(|pair| pair.key() != key);
        }
    }
}

/// What a JSON file is, from what it holds.
pub enum File {
    Collection(Collection),
    Environment(Environment),
}

/// Reads an exported file of either kind.
pub fn read(text: &str) -> Result<File, NotPostman> {
    let probe: Value = serde_json::from_str(text).map_err(|e| NotPostman(format!("Not JSON: {e}")))?;
    let inner = |name: &str| probe.get(name).filter(|inner| inner.is_object()).unwrap_or(&probe);
    if inner("collection").get("item").is_some() {
        Collection::from_json(text).map(File::Collection)
    } else if inner("environment").get("values").is_some() {
        Environment::from_json(text).map(File::Environment)
    } else {
        Err(NotPostman(
            "Neither a Postman collection (v2.0 or v2.1: `info` and `item`) nor an environment (`values`).".into(),
        ))
    }
}

/// Postman writes its files indented with tabs; so are these, to keep a diff of them small.
fn to_tabbed_json<T: Serialize>(value: &T) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    value.serialize(&mut serializer).expect("a collection is JSON");
    String::from_utf8(out).expect("JSON is UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = r#"{
        "info": { "_postman_id": "1", "name": "Small", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json", "_exporter_id": "7" },
        "item": [
            { "name": "Folder", "item": [
                { "name": "Get one", "event": [{ "listen": "test", "script": { "type": "text/javascript", "exec": ["pm.test('ok', () => {});", ""] } }],
                  "request": { "method": "GET", "header": [{ "key": "Accept", "value": "application/json", "disabled": true }],
                    "url": { "raw": "{{baseUrl}}/v1/:id?x=1", "host": ["{{baseUrl}}"], "path": ["v1", ":id"],
                      "query": [{ "key": "x", "value": "1" }], "variable": [{ "key": "id", "value": "7", "description": "(Required) id" }] },
                    "description": "Reads one" },
                  "response": [{ "name": "Success", "originalRequest": { "method": "GET", "header": [], "url": "http://a/b" },
                    "status": "OK", "code": 200, "_postman_previewlanguage": "json", "header": null, "cookie": [], "body": "{}" }] }
            ] },
            { "name": "Bare", "request": "https://example.com/a?b=c" }
        ],
        "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": "{{t}}", "type": "string" }] },
        "variable": [{ "key": "baseUrl", "value": "https://example.com" }, { "key": "n", "value": 3 }]
    }"#;

    #[test]
    fn a_collection_is_read_with_its_lenient_forms() {
        let mut collection = Collection::from_json(SMALL).unwrap();
        let mut next = 0;
        collection.number(&mut next);
        assert_eq!(next, 3);
        let one = collection.find(2).unwrap();
        let request = one.request.as_ref().unwrap();
        assert_eq!(request.url.raw, "{{baseUrl}}/v1/:id?x=1");
        assert!(request.header.as_ref().unwrap()[0].disabled());
        assert_eq!(request.url.variable.as_ref().unwrap()[0].description(), "(Required) id");
        assert_eq!(script(one.event.as_ref(), "test"), "pm.test('ok', () => {});\n");
        assert_eq!(script(one.event.as_ref(), "prerequest"), "");
        // A request that is only a string, and a URL that is only a string.
        let bare = collection.find(3).unwrap().request.as_ref().unwrap();
        assert_eq!((bare.method.as_str(), bare.url.raw.as_str()), ("GET", "https://example.com/a?b=c"));
        assert_eq!(bare.url.query.as_ref().unwrap()[0].value(), "c");
        let example = &one.response.as_ref().unwrap()[0];
        assert_eq!(example.original_request.as_ref().unwrap().url.host.as_ref().unwrap(), &["a"]);
        assert_eq!(example.header, None);
        assert_eq!(collection.auth.as_ref().unwrap().param("token"), "{{t}}");
        assert_eq!(collection.variable.as_ref().unwrap()[1].value(), "3");
        assert_eq!(collection.ancestors(2).unwrap()[0].name, "Folder");
        assert_eq!(collection.requests().len(), 2);
    }

    #[test]
    fn what_is_not_named_here_is_written_back() {
        let collection = Collection::from_json(SMALL).unwrap();
        let written: Value = serde_json::from_str(&collection.to_json()).unwrap();
        assert_eq!(written["info"]["_exporter_id"], "7");
        assert_eq!(written["item"][0]["item"][0]["response"][0]["_postman_previewlanguage"], "json");
        assert_eq!(written["item"][0]["item"][0]["response"][0]["cookie"], serde_json::json!([]));
        assert_eq!(written["variable"][1]["value"], 3);
        // Read again, it is the same collection.
        assert_eq!(Collection::from_json(&collection.to_json()).unwrap(), collection);
    }

    #[test]
    fn auth_parameters_are_rows_or_an_object() {
        let mut auth = Auth::of("basic");
        auth.set_param("username", "u");
        auth.set_param("password", "p");
        auth.set_param("username", "v");
        assert_eq!((auth.param("username"), auth.param("password")), ("v".into(), "p".into()));
        let old: Auth = serde_json::from_str(r#"{ "type": "apikey", "apikey": { "key": "X-Key", "value": "1" } }"#).unwrap();
        assert_eq!(old.param("key"), "X-Key");
    }

    #[test]
    fn scripts_are_set_and_an_empty_new_one_is_not_added() {
        let mut events = None;
        set_script(&mut events, "test", "  ");
        assert_eq!(events, None);
        set_script(&mut events, "prerequest", "a\nb");
        assert_eq!(script(events.as_ref(), "prerequest"), "a\nb");
        set_script(&mut events, "prerequest", "");
        assert_eq!(events.as_ref().unwrap()[0].script.as_ref().unwrap().exec, vec![""]);
    }

    #[test]
    fn an_environment_is_read_and_set() {
        let text = r#"{ "id": "e", "name": "Dev", "values": [
            { "key": "a", "value": "1", "enabled": true }, { "key": "b", "value": "2", "enabled": false }
        ], "_postman_variable_scope": "environment" }"#;
        let File::Environment(mut environment) = read(text).unwrap() else { panic!("an environment") };
        assert_eq!(environment.enabled().collect::<Vec<_>>(), vec![("a".to_string(), "1".to_string())]);
        environment.set("a", "3");
        environment.set("c", "4");
        environment.unset("b");
        assert_eq!(environment.enabled().count(), 2);
        assert!(matches!(read(SMALL).unwrap(), File::Collection(_)));
        assert!(read("{}").is_err());
        assert!(read(r#"{ "requests": [] }"#).is_err());
    }

    #[test]
    fn a_certificate_is_kept_with_what_it_is_for() {
        let mut extra = Map::new();
        assert_eq!(Certificate::of(&extra), None);
        extra.insert("certificate".into(), serde_json::json!({ "name": "pcc", "cert": { "src": "/a.crt" }, "key": "/a.key" }));
        let mut found = Certificate::of(&extra).unwrap();
        assert_eq!((found.crt.as_str(), found.key.as_str(), found.none), ("/a.crt", "/a.key", false));
        found.key.clear();
        found.pfx = "{{certs}}/a.pfx".into();
        found.passphrase = "p".into();
        Certificate::put(Some(&found), &mut extra);
        assert_eq!(
            extra["certificate"],
            serde_json::json!({ "name": "pcc", "cert": { "src": "/a.crt" }, "pfx": { "src": "{{certs}}/a.pfx" }, "passphrase": "p" })
        );
        assert_eq!(Certificate::of(&extra), Some(found));
        Certificate::put(Some(&Certificate { none: true, ..Default::default() }), &mut extra);
        assert_eq!(extra["certificate"], serde_json::json!({ "name": "pcc", "disabled": true }));
        assert!(Certificate::of(&extra).unwrap().none);
        Certificate::put(None, &mut extra);
        assert!(extra.is_empty());
    }
}
