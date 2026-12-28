//! Sends a Postman request and runs its scripts: what the Send button does, with no UI.
//!
//! [`run`] takes a [`Job`] (the request as it is edited, the scripts of the collection, the
//! folders and the request, the variables of every scope) and gives an [`Outcome`]: what was
//! sent, the answer, the tests and the variables as the scripts left them. Nothing is written
//! anywhere: the caller keeps what it wants of it.

pub mod cookies;
mod dynamic;
pub mod http;
mod script;

pub use cookies::{Cookie, Jar};
pub use http::{Certificate, Clients, HostCertificate, Options, Response, Sent, host_certificate};
pub use postman_collection::vars::{Scopes, Vars};

use postman_collection::{Auth, Request, url};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A header, a form field: a row that is sent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub key: String,
    pub value: String,
    /// `file` for a form field that is a file; its path is `src`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub src: String,
}

impl Field {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Field { key: key.into(), value: value.into(), ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WireBody {
    /// `none`, `raw`, `urlencoded`, `formdata`, `file`, `graphql`.
    pub mode: String,
    /// The text of a raw body; a GraphQL query; a file's path.
    pub raw: String,
    /// `json`, `text`, `xml`…: what a raw body is, for its `Content-Type`.
    pub language: String,
    /// GraphQL's variables, as JSON.
    pub variables: String,
    pub fields: Vec<Field>,
}

/// JSON without its `//` and `/* */` comments. What is inside a string is kept, and a line
/// that held only a comment goes with it.
pub fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['"', '/']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('"') {
            // To the closing quote, past the escaped ones.
            let mut end = rest.len();
            let mut escaped = false;
            for (index, c) in rest.char_indices().skip(1) {
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' | '\n' => {
                        end = index + 1;
                        break;
                    }
                    _ => {}
                }
            }
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with("//") {
            let end = rest.find('\n').unwrap_or(rest.len());
            rest = &rest[end..];
            out.truncate(out.trim_end_matches([' ', '\t']).len());
            if out.is_empty() || out.ends_with('\n') {
                rest = rest.strip_prefix('\n').unwrap_or(rest);
            }
        } else if rest.starts_with("/*") {
            rest = rest[2..].find("*/").map_or("", |end| &rest[end + 4..]);
        } else {
            out.push('/');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The request between its steps: what the scripts see as `pm.request` and may change, and
/// what is then sent. Variables are filled in after the pre-request scripts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Wire {
    pub method: String,
    pub url: String,
    pub headers: Vec<Field>,
    pub body: WireBody,
    /// The values of the address's `:name` segments.
    pub path_variables: Vec<Field>,
}

impl Wire {
    /// The rows of the request that are sent.
    pub fn of(request: &Request) -> Wire {
        let enabled = |rows: Option<&Vec<postman_collection::Pair>>| -> Vec<Field> {
            rows.into_iter()
                .flatten()
                .filter(|pair| !pair.disabled() && !pair.key().is_empty())
                .map(|pair| Field { key: pair.key(), value: pair.value(), kind: pair.kind(), src: pair.src() })
                .collect()
        };
        let body = match &request.body {
            Some(body) if body.extra.get("disabled").and_then(|v| v.as_bool()) != Some(true) => {
                let mode = body.mode.clone().unwrap_or_default();
                match mode.as_str() {
                    "raw" => WireBody {
                        mode,
                        raw: body.raw.clone().unwrap_or_default(),
                        language: body.language(),
                        ..Default::default()
                    },
                    "urlencoded" => WireBody { mode, fields: enabled(body.urlencoded.as_ref()), ..Default::default() },
                    "formdata" => WireBody { mode, fields: enabled(body.formdata.as_ref()), ..Default::default() },
                    "file" => WireBody { mode, raw: body.file_src(), ..Default::default() },
                    "graphql" => WireBody {
                        mode,
                        raw: body.graphql_part("query"),
                        variables: body.graphql_part("variables"),
                        ..Default::default()
                    },
                    _ => WireBody { mode: "none".into(), ..Default::default() },
                }
            }
            _ => WireBody { mode: "none".into(), ..Default::default() },
        };
        let mut headers = enabled(request.header.as_ref());
        headers.iter_mut().for_each(|header| header.kind.clear());
        Wire {
            method: if request.method.trim().is_empty() { "GET".into() } else { request.method.trim().to_uppercase() },
            url: request.url.raw.clone(),
            headers,
            body,
            path_variables: enabled(request.url.variable.as_ref()),
        }
    }

    /// Takes the comments out of a JSON body, as Postman does before it sends one: a line that
    /// is commented out in the editor is not sent.
    pub fn uncomment(&mut self) {
        match self.body.mode.as_str() {
            "raw" if self.body.language == "json" => self.body.raw = without_comments(&self.body.raw),
            "graphql" => self.body.variables = without_comments(&self.body.variables),
            _ => {}
        }
    }

    /// Fills the variables in everywhere and puts the path's variables into the address.
    fn resolve(&mut self, fill: &dyn Fn(&str) -> String) {
        let variables: Vec<(String, String)> =
            self.path_variables.drain(..).map(|field| (field.key, fill(&field.value))).collect();
        let address = url::with_path_variables(&self.url, |name| {
            variables.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
        });
        self.url = fill(&address);
        for header in &mut self.headers {
            header.key = fill(&header.key);
            header.value = fill(&header.value);
        }
        self.body.raw = fill(&self.body.raw);
        self.body.variables = fill(&self.body.variables);
        for field in &mut self.body.fields {
            field.key = fill(&field.key);
            field.value = fill(&field.value);
            field.src = fill(&field.src);
        }
    }

    fn has_header(&self, name: &str) -> bool {
        self.headers.iter().any(|header| header.key.eq_ignore_ascii_case(name))
    }

    /// Signs the request. The auth's values have their variables filled in by `fill`.
    /// Returns what could not be done, for the console.
    fn authorize(&mut self, auth: &Auth, fill: &dyn Fn(&str) -> String) -> Option<String> {
        let param = |name: &str| fill(&auth.param(name));
        match auth.kind().as_str() {
            "" | "noauth" => {}
            "bearer" => {
                if !self.has_header("authorization") {
                    self.headers.push(Field::new("Authorization", format!("Bearer {}", param("token"))));
                }
            }
            "basic" => {
                if !self.has_header("authorization") {
                    use base64::Engine;
                    let pair = format!("{}:{}", param("username"), param("password"));
                    let encoded = base64::engine::general_purpose::STANDARD.encode(pair);
                    self.headers.push(Field::new("Authorization", format!("Basic {encoded}")));
                }
            }
            "apikey" => {
                let (key, value) = (param("key"), param("value"));
                if key.is_empty() {
                    return None;
                }
                if param("in") == "query" {
                    let mut rows = url::query_of(&self.url);
                    rows.push((key, value));
                    self.url = url::with_query(&self.url, &rows);
                } else if !self.has_header(&key) {
                    self.headers.push(Field::new(key, value));
                }
            }
            "oauth2" => {
                let token = param("accessToken");
                if token.is_empty() {
                    return Some("OAuth 2.0: the collection holds no access token; get one in a pre-request script or use a Bearer token.".into());
                }
                if param("addTokenTo") == "queryParams" {
                    let mut rows = url::query_of(&self.url);
                    rows.push(("access_token".into(), token));
                    self.url = url::with_query(&self.url, &rows);
                } else if !self.has_header("authorization") {
                    let prefix = match param("headerPrefix") {
                        prefix if prefix.trim().is_empty() => "Bearer".to_string(),
                        prefix => prefix.trim().to_string(),
                    };
                    self.headers.push(Field::new("Authorization", format!("{prefix} {token}")));
                }
            }
            other => return Some(format!("Authorization of type \"{other}\" is not supported: the request is sent without it.")),
        }
        None
    }
}

/// A script and where it is from, for the messages about it.
#[derive(Clone, Debug, Default)]
pub struct Script {
    /// `collection`, a folder's name, `request`.
    pub origin: String,
    pub source: String,
}

pub struct Job {
    /// The request's name, as `pm.info.requestName`.
    pub name: String,
    pub request: Request,
    /// The authorization in effect: the request's own, or the nearest folder's, or the collection's.
    pub auth: Option<Auth>,
    /// The pre-request scripts, outermost first: the collection's, the folders', the request's.
    pub pre: Vec<Script>,
    /// The post-response scripts, in the same order.
    pub post: Vec<Script>,
    pub scopes: Scopes,
    pub options: Options,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Test {
    pub name: String,
    pub passed: bool,
    #[serde(default)]
    pub skipped: bool,
    #[serde(default)]
    pub error: String,
}

/// What goes to the console while a job runs.
#[derive(Clone, Debug)]
pub enum Log {
    /// `console.log` and the like, from a script; or a note of the engine's own.
    Line { level: Level, text: String },
    /// A request and what came of it: the job's own, or one a script sent (`pm.sendRequest`).
    Exchange { sent: Sent, result: Result<Response, String>, from_script: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Log,
    Info,
    Warn,
    Error,
}

pub type Sink = Arc<dyn Fn(Log) + Send + Sync>;

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub sent: Option<Sent>,
    pub response: Option<Response>,
    /// Why there is no response, or what went wrong in a script.
    pub error: Option<String>,
    /// The variables as the scripts left them.
    pub scopes: Scopes,
    pub tests: Vec<Test>,
}

/// Runs the job: the pre-request scripts, the request, the post-response scripts.
pub async fn run(job: Job, clients: Arc<Clients>, sink: Sink) -> Outcome {
    let Job { name, request, auth, pre, post, scopes, options } = job;
    let mut outcome = Outcome { scopes, ..Default::default() };
    let mut wire = Wire::of(&request);

    let pre: Vec<Script> = pre.into_iter().filter(|script| !script::is_empty(&script.source)).collect();
    if !pre.is_empty() {
        let host = script::Host { clients: clients.clone(), options: options.clone(), sink: sink.clone() };
        let state = script::State { name: name.clone(), event: "prerequest", wire, scopes: outcome.scopes.clone(), response: None };
        let ran = script::run(host, pre, state).await;
        wire = ran.wire;
        outcome.scopes = ran.scopes;
        outcome.tests.extend(ran.tests);
        if let Some(error) = ran.error {
            outcome.error = Some(format!("The request was not sent. {error}"));
            return outcome;
        }
        if ran.skip {
            outcome.error = Some("The pre-request script skipped the request (pm.execution.skipRequest).".into());
            return outcome;
        }
    }

    let fill = |text: &str| postman_collection::vars::fill(text, &|name| {
        outcome.scopes.get(name).map(str::to_string).or_else(|| dynamic::value(name))
    });
    wire.uncomment();
    wire.resolve(&fill);
    if let Some(note) = auth.as_ref().and_then(|auth| wire.authorize(auth, &fill)) {
        sink(Log::Line { level: Level::Warn, text: note });
    }

    let (sent, result) = http::send(&wire, &options, &clients).await;
    sink(Log::Exchange { sent: sent.clone(), result: result.clone(), from_script: false });
    outcome.sent = Some(sent);
    let response = match result {
        Ok(response) => response,
        Err(error) => {
            outcome.error = Some(error);
            return outcome;
        }
    };

    let post: Vec<Script> = post.into_iter().filter(|script| !script::is_empty(&script.source)).collect();
    if !post.is_empty() {
        let host = script::Host { clients, options, sink };
        let state =
            script::State { name, event: "test", wire, scopes: outcome.scopes.clone(), response: Some(response.clone()) };
        let ran = script::run(host, post, state).await;
        outcome.scopes = ran.scopes;
        outcome.tests.extend(ran.tests);
        outcome.error = ran.error;
    }
    outcome.response = Some(response);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use postman_collection::{Body, Pair};

    #[test]
    fn the_wire_takes_the_rows_that_are_sent_and_fills_them() {
        let mut request = Request::new("post", "{{base}}/v1/:id/x?a={{a}}");
        let mut off = Pair::new("X-Off", "1");
        off.set_disabled(true);
        request.header = Some(vec![Pair::new("X-On", "{{a}}"), off, Pair::new("", "nameless")]);
        request.url.variable.as_mut().unwrap()[0].set("value", "{{id}}");
        request.body = Some(Body {
            mode: Some("urlencoded".into()),
            urlencoded: Some(vec![Pair::new("k", "{{a}} b")]),
            ..Default::default()
        });
        let mut wire = Wire::of(&request);
        assert_eq!((wire.method.as_str(), wire.headers.len()), ("POST", 1));
        let mut scopes = Scopes::default();
        scopes.collection.insert("base".into(), "http://h".into());
        scopes.environment.insert("a".into(), "1".into());
        scopes.local.insert("id".into(), "42".into());
        wire.resolve(&|text| scopes.fill(text));
        assert_eq!(wire.url, "http://h/v1/42/x?a=1");
        assert_eq!(wire.headers[0].value, "1");
        assert_eq!(wire.body.fields[0].value, "1 b");
    }

    #[test]
    fn the_comments_of_a_json_body_are_not_sent() {
        let text = "{\n  \"a\": [\n    \"x\",\n    // \"y\",\n    \"z\" // last\n  ],\n  /* off */ \"u\": \"http://h/*x*/\\\"//\"\n}";
        let clean = "{\n  \"a\": [\n    \"x\",\n    \"z\"\n  ],\n   \"u\": \"http://h/*x*/\\\"//\"\n}";
        assert_eq!(without_comments(text), clean);
        assert!(serde_json::from_str::<serde_json::Value>(clean).is_ok());
        assert_eq!(without_comments("// only\n{}"), "{}");

        let mut request = Request::new("post", "http://h");
        let mut body = Body { mode: Some("raw".into()), raw: Some("a // b".into()), ..Default::default() };
        request.body = Some(body.clone());
        let mut wire = Wire::of(&request);
        wire.uncomment();
        assert_eq!(wire.body.raw, "a // b", "only JSON has comments");
        body.set_language("json");
        request.body = Some(body);
        let mut wire = Wire::of(&request);
        wire.uncomment();
        assert_eq!(wire.body.raw, "a");
    }

    #[test]
    fn a_request_is_signed_unless_it_signs_itself() {
        let same = |text: &str| text.to_string();
        let mut wire = Wire { url: "http://h/a?x=1".into(), ..Default::default() };
        let mut basic = Auth::of("basic");
        basic.set_param("username", "Aladdin");
        basic.set_param("password", "open sesame");
        assert_eq!(wire.authorize(&basic, &same), None);
        assert_eq!(wire.headers[0].value, "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==");
        // The header the request has wins.
        let mut bearer = Auth::of("bearer");
        bearer.set_param("token", "t");
        wire.authorize(&bearer, &same);
        assert_eq!(wire.headers.len(), 1);
        let mut key = Auth::of("apikey");
        key.set_param("key", "k");
        key.set_param("value", "v");
        key.set_param("in", "query");
        wire.authorize(&key, &same);
        assert_eq!(wire.url, "http://h/a?x=1&k=v");
        assert!(wire.authorize(&Auth::of("awsv4"), &same).is_some());
    }
}
