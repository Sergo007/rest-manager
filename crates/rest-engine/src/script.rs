//! Runs Postman scripts: JavaScript in Boa (an engine written in Rust), with the `pm` object of
//! `prelude.js` around it. The scripts of one step (all the pre-request ones, or all the
//! post-response ones) share one context and run on a thread of tokio's blocking pool;
//! `pm.sendRequest` goes out through the same clients as the request itself.

use crate::http::{self, Clients, Options, Response};
use crate::{Level, Log, Scopes, Script, Sink, Test, Vars, Wire, dynamic};
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction, Source, js_string, property::Attribute};
use serde::Deserialize;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

const PRELUDE: &str = include_str!("prelude.js");
/// How long the timers of one step may keep it waiting.
const TIMERS: Duration = Duration::from_secs(60);

/// What a script reaches outside itself with.
pub struct Host {
    pub clients: Arc<Clients>,
    pub options: Options,
    pub sink: Sink,
}

pub struct State {
    pub name: String,
    /// `prerequest` or `test`.
    pub event: &'static str,
    pub wire: Wire,
    pub scopes: Scopes,
    pub response: Option<Response>,
}

pub struct Ran {
    pub wire: Wire,
    pub scopes: Scopes,
    pub tests: Vec<Test>,
    /// The first error: of syntax, thrown, or in a callback.
    pub error: Option<String>,
    pub skip: bool,
}

/// A script with nothing to run: blank, or only comments.
pub fn is_empty(source: &str) -> bool {
    let mut rest = source;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.split_once('\n').map_or("", |(_, rest)| rest);
        } else if let Some(after) = rest.strip_prefix("/*") {
            match after.split_once("*/") {
                Some((_, after)) => rest = after,
                None => return true,
            }
        } else {
            return rest.is_empty();
        }
    }
}

struct Live {
    host: Host,
    runtime: tokio::runtime::Handle,
}

thread_local! {
    /// The host of the script this thread runs now: Boa's native functions cannot capture it.
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

fn text(args: &[JsValue], index: usize, context: &mut Context) -> JsResult<String> {
    match args.get(index) {
        Some(value) => Ok(value.to_string(context)?.to_std_string_lossy()),
        None => Ok(String::new()),
    }
}

fn string(text: impl AsRef<str>) -> JsValue {
    JsValue::from(JsString::from(text.as_ref()))
}

fn log(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let level = match text(args, 0, context)?.as_str() {
        "info" => Level::Info,
        "warn" => Level::Warn,
        "error" => Level::Error,
        _ => Level::Log,
    };
    let text = text(args, 1, context)?;
    LIVE.with(|live| {
        if let Some(live) = live.borrow().as_ref() {
            (live.host.sink)(Log::Line { level, text });
        }
    });
    Ok(JsValue::undefined())
}

/// The response as a script's `pm.response` is made of it.
fn response_json(response: &Response) -> serde_json::Value {
    serde_json::json!({
        "code": response.code,
        "status": response.reason,
        "headers": response.headers.iter().map(|(key, value)| serde_json::json!({ "key": key, "value": value })).collect::<Vec<_>>(),
        "body": response.text(),
        "time": response.time.as_millis() as u64,
        "size": response.body.len(),
    })
}

/// `pm.sendRequest`: sends, and waits for the answer on this thread.
fn send(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let given = text(args, 0, context)?;
    let answer = LIVE.with(|live| {
        let live = live.borrow();
        let Some(live) = live.as_ref() else { return serde_json::json!({ "error": "No host." }) };
        let wire: Wire = match serde_json::from_str(&given) {
            Ok(wire) => wire,
            Err(error) => return serde_json::json!({ "error": format!("pm.sendRequest: {error}") }),
        };
        let (sent, result) = live.runtime.block_on(http::send(&wire, &live.host.options, &live.host.clients));
        (live.host.sink)(Log::Exchange { sent, result: result.clone(), from_script: true });
        match result {
            Ok(response) => response_json(&response),
            Err(error) => serde_json::json!({ "error": error }),
        }
    });
    Ok(string(answer.to_string()))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CookieAsk {
    /// `list`, `set`, `unset`, `clear`.
    op: String,
    url: String,
    name: String,
    /// The cookie to set, as `Set-Cookie` writes one.
    text: String,
}

/// `pm.cookies` and `pm.cookies.jar()`: the jar the requests share, asked by address.
fn cookies(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let given = text(args, 0, context)?;
    let answer = LIVE.with(|live| {
        let live = live.borrow();
        let Some(live) = live.as_ref() else { return serde_json::json!({ "error": "No host." }) };
        let ask: CookieAsk = match serde_json::from_str(&given) {
            Ok(ask) => ask,
            Err(error) => return serde_json::json!({ "error": format!("pm.cookies: {error}") }),
        };
        let Some(url) = crate::cookies::address(&ask.url) else {
            return serde_json::json!({ "error": format!("pm.cookies: \"{}\" is not an address.", ask.url) });
        };
        let jar = &live.host.clients.jar;
        match ask.op.as_str() {
            "set" => match jar.set_text(&ask.text, &url, true) {
                Some(cookie) => serde_json::json!({ "cookie": cookie }),
                None => serde_json::json!({ "error": format!("pm.cookies: \"{}\" is not a cookie {} can have.", ask.text, url.host_str().unwrap_or("")) }),
            },
            "unset" => {
                jar.remove_for(&url, Some(&ask.name));
                serde_json::json!({})
            }
            "clear" => {
                jar.remove_for(&url, None);
                serde_json::json!({})
            }
            _ => serde_json::json!({ "cookies": jar.for_url(&url) }),
        }
    });
    Ok(string(answer.to_string()))
}

fn dynamic_value(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    Ok(string(dynamic::value(&text(args, 0, context)?).unwrap_or_default()))
}

/// `btoa`: every character is a byte.
fn btoa(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    use base64::Engine;
    let given = text(args, 0, context)?;
    let bytes: Option<Vec<u8>> = given.chars().map(|c| u8::try_from(c as u32).ok()).collect();
    match bytes {
        Some(bytes) => Ok(string(base64::engine::general_purpose::STANDARD.encode(bytes))),
        None => Err(boa_engine::JsNativeError::range().with_message("btoa: the string has characters outside of Latin-1").into()),
    }
}

fn atob(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    use base64::Engine;
    let given: String = text(args, 0, context)?.chars().filter(|c| !c.is_whitespace()).collect();
    let engine = base64::engine::general_purpose::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::general_purpose::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    match engine.decode(given) {
        Ok(bytes) => Ok(string(bytes.into_iter().map(|byte| byte as char).collect::<String>())),
        Err(_) => Err(boa_engine::JsNativeError::error().with_message("atob: the string is not base64").into()),
    }
}

#[derive(Deserialize)]
struct Collected {
    vars: CollectedVars,
    request: Wire,
    tests: Vec<Test>,
    error: Option<String>,
    skip: bool,
}

#[derive(Deserialize)]
struct CollectedVars {
    globals: Vars,
    collection: Vars,
    environment: Vars,
    local: Vars,
}

/// Runs the scripts in order, on a blocking thread, and gives back what they left.
pub async fn run(host: Host, scripts: Vec<Script>, state: State) -> Ran {
    let runtime = tokio::runtime::Handle::current();
    let fallback = (state.wire.clone(), state.scopes.clone());
    let joined = tokio::task::spawn_blocking(move || {
        LIVE.with(|live| *live.borrow_mut() = Some(Live { host, runtime }));
        let ran = run_here(scripts, state);
        LIVE.with(|live| *live.borrow_mut() = None);
        ran
    })
    .await;
    joined.unwrap_or_else(|error| Ran {
        wire: fallback.0,
        scopes: fallback.1,
        tests: Vec::new(),
        error: Some(format!("The script stopped: {error}")),
        skip: false,
    })
}

fn message(error: &boa_engine::JsError, context: &mut Context) -> String {
    match error.try_native(context) {
        Ok(native) => native.to_string(),
        Err(_) => error.to_string(),
    }
}

fn run_here(scripts: Vec<Script>, state: State) -> Ran {
    let State { name, event, wire, scopes, response } = state;
    let label = if event == "prerequest" { "Pre-request script" } else { "Post-response script" };
    let failed = |error: String, wire: Wire, scopes: Scopes| Ran { wire, scopes, tests: Vec::new(), error: Some(error), skip: false };

    let given = serde_json::json!({
        "name": name,
        "event": event,
        "vars": { "globals": scopes.globals, "collection": scopes.collection, "environment": scopes.environment, "local": scopes.local },
        "request": wire,
        "response": response.as_ref().map(response_json),
    });
    let mut context = Context::default();
    let natives: [(JsString, usize, fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>); 6] = [
        (js_string!("__log"), 2, log),
        (js_string!("__send"), 1, send),
        (js_string!("__cookies"), 1, cookies),
        (js_string!("__dynamic"), 1, dynamic_value),
        (js_string!("__btoa"), 1, btoa),
        (js_string!("__atob"), 1, atob),
    ];
    for (name, length, function) in natives {
        if let Err(error) = context.register_global_builtin_callable(name, length, NativeFunction::from_fn_ptr(function)) {
            return failed(format!("The script engine could not start: {error}"), wire, scopes);
        }
    }
    let registered =
        context.register_global_property(js_string!("__state"), JsString::from(given.to_string().as_str()), Attribute::all());
    if let Err(error) = registered.and_then(|()| context.eval(Source::from_bytes(PRELUDE)).map(drop)) {
        let error = message(&error, &mut context);
        return failed(format!("The script engine could not start: {error}"), wire, scopes);
    }

    let mut first_error: Option<String> = None;
    let deadline = Instant::now() + TIMERS;
    for script in &scripts {
        let origin = format!("{label} ({})", script.origin);
        let begin = format!("__begin({})", serde_json::Value::String(origin.clone()));
        let _ = context.eval(Source::from_bytes(&begin));
        // An async function around the source: `await` works at its top level, and what it
        // declares stays its own. On one line with the first of the source, so that the line
        // numbers of an error are the script's.
        let wrapped = format!("(async function () {{ {}\n}})().catch(__uncaught);", script.source);
        if let Err(error) = context.eval(Source::from_bytes(&wrapped)) {
            let error = format!("{origin}: {}", message(&error, &mut context));
            LIVE.with(|live| {
                if let Some(live) = live.borrow().as_ref() {
                    (live.host.sink)(Log::Line { level: Level::Error, text: error.clone() });
                }
            });
            first_error.get_or_insert(error);
            break;
        }
        // Promises, then the timers the script set, until nothing is left to run.
        loop {
            if let Err(error) = context.run_jobs() {
                first_error.get_or_insert(format!("{origin}: {}", message(&error, &mut context)));
                break;
            }
            let wait = context.eval(Source::from_bytes("__nextTimer()")).ok().and_then(|value| value.as_number()).unwrap_or(-1.);
            if wait < 0. {
                break;
            }
            let wait = Duration::from_millis(wait as u64);
            if Instant::now() + wait > deadline {
                first_error.get_or_insert(format!("{origin}: its timers ran for more than {} s and were stopped.", TIMERS.as_secs()));
                break;
            }
            std::thread::sleep(wait);
            let _ = context.eval(Source::from_bytes("__fireTimer()"));
        }
        // An error thrown in a script, or in a callback of it: the scripts after it do not run.
        let thrown = context.eval(Source::from_bytes("__failed()")).ok().and_then(|value| value.as_boolean()).unwrap_or(false);
        if first_error.is_some() || thrown {
            break;
        }
    }

    let collected = context
        .eval(Source::from_bytes("__collect()"))
        .map_err(|error| message(&error, &mut context))
        .and_then(|value| value.as_string().map(|text| text.to_std_string_lossy()).ok_or_else(|| "nothing was collected".to_string()))
        .and_then(|text| serde_json::from_str::<Collected>(&text).map_err(|error| error.to_string()));
    match collected {
        Ok(collected) => Ran {
            wire: collected.request,
            scopes: Scopes {
                globals: collected.vars.globals,
                collection: collected.vars.collection,
                environment: collected.vars.environment,
                local: collected.vars.local,
            },
            tests: collected.tests,
            error: first_error.or(collected.error),
            skip: collected.skip,
        },
        Err(error) => failed(first_error.unwrap_or(format!("{label}: what it changed could not be read: {error}")), wire, scopes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> (Host, Arc<std::sync::Mutex<Vec<String>>>) {
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = lines.clone();
        let sink: Sink = Arc::new(move |log| {
            if let Log::Line { level, text } = log {
                kept.lock().unwrap().push(format!("{level:?}: {text}"));
            }
        });
        (Host { clients: Arc::default(), options: Options::default(), sink }, lines)
    }

    fn state(event: &'static str, response: Option<Response>) -> State {
        let mut scopes = Scopes::default();
        scopes.collection.insert("baseUrl".into(), "http://h".into());
        scopes.environment.insert("who".into(), "env".into());
        scopes.globals.insert("who".into(), "global".into());
        let wire = Wire { method: "GET".into(), url: "{{baseUrl}}/a?x=1".into(), ..Default::default() };
        State { name: "A request".into(), event, wire, scopes, response }
    }

    fn one(source: &str) -> Vec<Script> {
        vec![Script { origin: "request".into(), source: source.into() }]
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pre_request_script_changes_the_request_and_the_variables() {
        let (host, lines) = host();
        let source = r#"
            pm.request.headers.add("Authorization: Bearer " + pm.variables.get("who"));
            pm.request.headers.add({ key: "x-customer-code", value: "bhs" });
            pm.request.headers.upsert({ key: "X-Customer-Code", value: "ags" });
            pm.request.url.addQueryParams("y=2");
            pm.environment.set("n", 5);
            pm.collectionVariables.set("o", { a: 1 });
            pm.globals.unset("who");
            pm.variables.set("local", pm.variables.replaceIn("{{baseUrl}}/{{who}}/{{$timestamp}}"));
            console.log("hello", { a: [1, 2] }, pm.info.eventName, pm.request.url.toString());
            let token = await Promise.resolve("t");
            setTimeout(() => pm.environment.set("later", token + btoa("a:b") + atob("eA==")), 5);
        "#;
        let ran = run(host, one(source), state("prerequest", None)).await;
        assert_eq!(ran.error, None);
        let headers: Vec<_> = ran.wire.headers.iter().map(|h| (h.key.as_str(), h.value.as_str())).collect();
        assert_eq!(headers, [("Authorization", "Bearer env"), ("x-customer-code", "ags")]);
        assert_eq!(ran.wire.url, "{{baseUrl}}/a?x=1&y=2");
        assert_eq!(ran.scopes.environment["n"], "5");
        assert_eq!(ran.scopes.environment["later"], "tYTpix");
        assert_eq!(ran.scopes.collection["o"], r#"{"a":1}"#);
        assert!(!ran.scopes.globals.contains_key("who"));
        assert!(ran.scopes.local["local"].starts_with("http://h/env/1"));
        let lines = lines.lock().unwrap();
        assert!(lines[0].starts_with("Log: hello {\n  \"a\": ["), "{lines:?}");
        assert!(lines[0].ends_with("prerequest {{baseUrl}}/a?x=1&y=2"), "{lines:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tests_pass_and_fail_with_their_reasons() {
        let (host, _) = host();
        let response = Response {
            code: 201,
            reason: "Created".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Arc::new(br#"{"id":7,"tags":["a","b"],"owner":{"name":"Ada"}}"#.to_vec()),
            time: Duration::from_millis(12),
            ..Default::default()
        };
        let source = r#"
            pm.test("status", () => { pm.response.to.have.status(201); pm.response.to.be.success; pm.response.to.have.status("Created"); });
            pm.test("body", function () {
                const json = pm.response.json();
                pm.expect(json.id).to.equal(7).and.to.be.a("number");
                pm.expect(json.tags).to.be.an("array").that.includes("a");
                pm.expect(json.tags).to.have.lengthOf(2);
                pm.expect(json).to.have.property("owner").that.deep.equals({ name: "Ada" });
                pm.expect(json).to.have.nested.property("owner.name", "Ada");
                pm.expect(json.missing).to.be.undefined;
                pm.expect(json.id).to.be.above(6).and.below(8).and.oneOf([7, 8]);
                pm.expect(pm.response.headers.get("content-type")).to.include("json");
                pm.expect(pm.response.responseTime).to.be.below(1000);
                pm.expect(() => { throw new Error("boom") }).to.throw("boom");
                pm.response.to.have.jsonBody("owner.name", "Ada");
                pm.response.to.not.be.error;
            });
            pm.test("fails", () => { pm.expect(pm.response.code).to.equal(200); });
            pm.test("throws", () => { undefinedFunction(); });
            pm.test.skip("skipped", () => {});
            tests["legacy"] = responseCode.code === 201 && responseBody.length > 0;
        "#;
        let ran = run(host, one(source), state("test", Some(response))).await;
        assert_eq!(ran.error, None);
        let seen: Vec<_> = ran.tests.iter().map(|t| (t.name.as_str(), t.passed, t.skipped)).collect();
        assert_eq!(seen, [("status", true, false), ("body", true, false), ("fails", false, false), ("throws", false, false), ("skipped", true, true), ("legacy", true, false)]);
        assert_eq!(ran.tests[1].error, "");
        assert_eq!(ran.tests[2].error, "AssertionError: expected 201 to equal 200");
        assert!(ran.tests[3].error.contains("undefinedFunction"), "{}", ran.tests[3].error);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn errors_are_told_with_where_they_are_from_and_stop_the_rest() {
        let (host, lines) = host();
        let scripts = vec![
            Script { origin: "collection".into(), source: "pm.environment.set('a', '1');\nnull.x;".into() },
            Script { origin: "request".into(), source: "pm.environment.set('b', '2');".into() },
        ];
        let ran = run(host, scripts, state("prerequest", None)).await;
        let error = ran.error.unwrap();
        assert!(error.starts_with("Pre-request script (collection): TypeError"), "{error}");
        assert_eq!((ran.scopes.environment.get("a").map(String::as_str), ran.scopes.environment.get("b")), (Some("1"), None));
        assert!(lines.lock().unwrap()[0].starts_with("Error: Pre-request script (collection)"));

        let (host, _) = self::host();
        let ran = run(host, one("let a = ;"), state("prerequest", None)).await;
        assert!(ran.error.unwrap().starts_with("Pre-request script (request): SyntaxError"));
        let (host, _) = self::host();
        let ran = run(host, one("pm.execution.skipRequest(); require('lodash');"), state("prerequest", None)).await;
        assert!(ran.skip && ran.error.unwrap().contains("lodash"));
    }

    #[test]
    fn a_script_of_comments_is_empty() {
        assert!(is_empty("  \n// pm.x\n/* a\n b */ // c"));
        assert!(is_empty(""));
        assert!(!is_empty("// a\npm.x"));
        assert!(!is_empty("/* a */ 1"));
    }
}
