//! The whole of a job against a server on this machine: the scripts, the request, the answer.

use postman_collection::{Auth, Body, Pair, Request};
use rest_engine::{Clients, Job, Log, Options, Scopes, Script, Sink, run};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A server that answers every request with what it was asked, as JSON; `/token` gives a token.
async fn server() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let read = stream.read(&mut chunk).await.unwrap_or(0);
                    bytes.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| line.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                            .unwrap_or(0);
                        if body.len() >= length {
                            break (head.to_string(), body.to_string());
                        }
                    }
                    if read == 0 {
                        return;
                    }
                };
                let line = head.lines().next().unwrap_or("").to_string();
                let answer = if line.contains(" /token ") {
                    r#"{"token":"tok-123"}"#.to_string()
                } else {
                    serde_json::json!({ "line": line, "head": head.to_lowercase(), "body": body }).to_string()
                };
                let status = if line.contains("/missing") { "404 Not Found" } else { "200 OK" };
                let cookie = if line.contains(" /login ") { "Set-Cookie: sid=s1; Path=/; HttpOnly\r\nSet-Cookie: page=p; Max-Age=600\r\n" } else { "" };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{cookie}Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    format!("http://{address}")
}

fn job(base: &str, request: Request) -> Job {
    let mut scopes = Scopes::default();
    scopes.collection.insert("baseUrl".into(), base.into());
    Job { name: "Echo".into(), request, auth: None, pre: Vec::new(), post: Vec::new(), scopes, options: Options::default() }
}

fn sink() -> (Sink, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let sink: Sink = Arc::new(move |log| {
        kept.lock().unwrap().push(match log {
            Log::Line { level, text } => format!("{level:?}: {text}"),
            Log::Exchange { sent, result, from_script } => {
                format!("{} {} {} script={from_script}", sent.method, sent.url, result.map_or_else(|e| e, |r| r.code.to_string()))
            }
        });
    });
    (sink, lines)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_collection_fetch_a_token_as_the_athena_ones_do() {
    let base = server().await;
    let mut request = Request::new("POST", "{{baseUrl}}/v1/:practiceid/chart?limit={{limit}}");
    request.url.variable.as_mut().unwrap()[0].set("value", "{{practiceid1}}");
    request.header = Some(vec![Pair::new("X-One", "1")]);
    request.body = Some(Body {
        mode: Some("urlencoded".into()),
        urlencoded: Some(vec![Pair::new("note", "a b&c"), Pair::new("who", "{{who}}")]),
        ..Default::default()
    });
    let mut job = job(&base, request);
    job.scopes.collection.insert("practiceid1".into(), "195".into());
    job.scopes.environment.insert("limit".into(), "10".into());
    job.pre = vec![
        Script {
            origin: "collection".into(),
            source: r#"
                pm.sendRequest(pm.variables.get("baseUrl") + "/token", function (err, response) {
                    if (!err) {
                        let token = response.json().token;
                        pm.variables.set("access_token", token);
                        pm.request.headers.add("Authorization: Bearer " + token);
                    }
                });
                pm.request.headers.add("x-customer-code: bhs");
            "#
            .into(),
        },
        Script { origin: "request".into(), source: "pm.variables.set('who', 'me'); // after the collection's".into() },
    ];
    job.post = vec![Script {
        origin: "request".into(),
        source: r#"
            pm.test("it is echoed", () => {
                const json = pm.response.json();
                pm.response.to.have.status(200);
                pm.expect(json.line).to.equal("POST /v1/195/chart?limit=10 HTTP/1.1");
                pm.expect(json.head).to.include("authorization: bearer tok-123").and.include("x-customer-code: bhs").and.include("x-one: 1");
                pm.expect(json.head).to.include("content-type: application/x-www-form-urlencoded");
                pm.expect(json.body).to.equal("note=a+b%26c&who=me");
            });
            pm.environment.set("seen", pm.response.json().line.split(" ")[0]);
        "#
        .into(),
    }];
    let (sink, lines) = sink();
    let outcome = run(job, Arc::new(Clients::default()), sink).await;
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.tests.len(), 1);
    assert!(outcome.tests[0].passed, "{}", outcome.tests[0].error);
    assert_eq!(outcome.scopes.environment["seen"], "POST");
    assert_eq!(outcome.scopes.local["access_token"], "tok-123");
    let response = outcome.response.unwrap();
    assert_eq!((response.code, response.reason.as_str(), response.media_type().as_str()), (200, "OK", "application/json"));
    let sent = outcome.sent.unwrap();
    assert!(sent.url.ends_with("/v1/195/chart?limit=10"));
    assert_eq!(sent.body, "note=a+b%26c&who=me");
    let lines = lines.lock().unwrap();
    assert!(lines[0].ends_with("/token 200 script=true"), "{lines:?}");
    assert!(lines[1].ends_with("limit=10 200 script=false"), "{lines:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn bodies_and_authorization_go_out_as_postman_sends_them() {
    let base = server().await;
    let clients = Arc::new(Clients::default());

    let mut request = Request::new("PUT", "{{baseUrl}}/json");
    let mut body = Body { mode: Some("raw".into()), raw: Some(r#"{"a":"{{a}}"}"#.into()), ..Default::default() };
    body.set_language("json");
    request.body = Some(body);
    let mut job1 = job(&base, request);
    job1.scopes.environment.insert("a".into(), "1".into());
    let mut auth = Auth::of("bearer");
    auth.set_param("token", "{{a}}-t");
    job1.auth = Some(auth);
    let outcome = run(job1, clients.clone(), sink().0).await;
    let echo: serde_json::Value = serde_json::from_slice(&outcome.response.unwrap().body).unwrap();
    assert_eq!(echo["body"], r#"{"a":"1"}"#);
    let head = echo["head"].as_str().unwrap();
    assert!(head.contains("content-type: application/json") && head.contains("authorization: bearer 1-t"), "{head}");
    assert!(head.contains("user-agent: rest-manager/"));

    let mut request = Request::new("POST", "{{baseUrl}}/form");
    request.body = Some(Body { mode: Some("formdata".into()), formdata: Some(vec![Pair::new("field", "value")]), ..Default::default() });
    let outcome = run(job(&base, request), clients.clone(), sink().0).await;
    let echo: serde_json::Value = serde_json::from_slice(&outcome.response.unwrap().body).unwrap();
    assert!(echo["head"].as_str().unwrap().contains("content-type: multipart/form-data; boundary="));
    assert!(echo["body"].as_str().unwrap().contains("name=\"field\"\r\n\r\nvalue"));

    let mut request = Request::new("POST", "{{baseUrl}}/graphql");
    request.body = Some(Body {
        mode: Some("graphql".into()),
        graphql: Some(serde_json::json!({ "query": "{ me }", "variables": "{\"n\": 1}" })),
        ..Default::default()
    });
    let outcome = run(job(&base, request), clients.clone(), sink().0).await;
    let echo: serde_json::Value = serde_json::from_slice(&outcome.response.unwrap().body).unwrap();
    assert_eq!(echo["body"], r#"{"query":"{ me }","variables":{"n":1}}"#);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_sent_is_said() {
    let base = server().await;
    let clients = Arc::new(Clients::default());
    let outcome = run(job(&base, Request::new("GET", "{{nowhere}}/a/{{b}}")), clients.clone(), sink().0).await;
    assert_eq!(
        outcome.error.unwrap(),
        "The address has variables with no value: {{nowhere}}, {{b}}. Set them in the environment or the collection."
    );
    let outcome = run(job(&base, Request::new("GET", "http://127.0.0.1:1/")), clients.clone(), sink().0).await;
    assert!(outcome.error.unwrap().starts_with("Could not connect"));
    let mut failing = job(&base, Request::new("GET", "{{baseUrl}}/missing"));
    failing.pre = vec![Script { origin: "request".into(), source: "throw new Error('no');".into() }];
    let outcome = run(failing, clients.clone(), sink().0).await;
    assert_eq!(outcome.error.unwrap(), "The request was not sent. Pre-request script (request): Error: no");
    let outcome = run(job(&base, Request::new("GET", "{{baseUrl}}/missing")), clients, sink().0).await;
    assert_eq!(outcome.response.unwrap().code, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_are_kept_sent_back_and_open_to_scripts() {
    let base = server().await;
    let clients = Arc::new(Clients::default());
    let (sink, _) = sink();

    // The server sets two; the script after the answer sees them and sets a third.
    let mut login = job(&base, Request::new("GET", "{{baseUrl}}/login"));
    login.post = vec![Script {
        origin: "request".into(),
        source: r#"
            pm.test("the answer's cookies are in pm.cookies", () => {
                pm.expect(pm.cookies.get("sid")).to.equal("s1");
                pm.expect(pm.cookies.has("page")).to.be.true;
                pm.expect(pm.cookies.toObject()).to.deep.equal({ page: "p", sid: "s1" });
            });
            const jar = pm.cookies.jar();
            const made = await jar.set(pm.variables.get("baseUrl"), { name: "mine", value: "m 1", httpOnly: true });
            pm.environment.set("made", made.name + "@" + made.domain + made.path);
            jar.set("{{baseUrl}}/deep", "byName", "n", (error, cookie) => pm.environment.set("byName", error ? String(error) : cookie.value));
            jar.get("{{baseUrl}}", "sid", (error, value) => pm.environment.set("got", value));
            jar.getAll("{{baseUrl}}", (error, all) => pm.environment.set("names", all.map((c) => c.name).sort().join(",")));
            jar.unset("{{baseUrl}}", "page", (error) => pm.environment.set("unset", String(error)));
            jar.set("{{baseUrl}}", { name: "far", value: "1", domain: "elsewhere.test" }, (error) => pm.environment.set("refused", error ? "yes" : "no"));
        "#
        .into(),
    }];
    let outcome = run(login, clients.clone(), sink.clone()).await;
    assert_eq!(outcome.error, None);
    assert!(outcome.tests.iter().all(|test| test.passed), "{:?}", outcome.tests);
    let env = &outcome.scopes.environment;
    assert_eq!(env["made"], "mine@127.0.0.1/");
    assert_eq!((env["byName"].as_str(), env["got"].as_str(), env["unset"].as_str(), env["refused"].as_str()), ("n", "s1", "null", "yes"));
    assert_eq!(env["names"], "byName,mine,page,sid");
    let names: Vec<String> = clients.jar.all().into_iter().map(|cookie| cookie.name).collect();
    assert_eq!(names, ["byName", "mine", "sid"]);

    // The next request carries them, and says so in what was sent.
    let mut next = job(&base, Request::new("GET", "{{baseUrl}}/echo"));
    next.pre = vec![Script { origin: "request".into(), source: r#"pm.environment.set("before", pm.cookies.get("mine"));"#.into() }];
    let outcome = run(next, clients.clone(), sink.clone()).await;
    assert_eq!(outcome.scopes.environment["before"], "m 1");
    let sent = outcome.sent.unwrap();
    assert!(sent.headers.contains(&("cookie".to_string(), "byName=n; mine=m 1; sid=s1".to_string())), "{:?}", sent.headers);
    let echoed: serde_json::Value = serde_json::from_str(&outcome.response.unwrap().text()).unwrap();
    assert!(echoed["head"].as_str().unwrap().contains("cookie: byname=n; mine=m 1; sid=s1"), "{echoed}");

    // A Cookie header of the request's own is sent in place of the jar's.
    let mut own = Request::new("GET", "{{baseUrl}}/echo");
    own.header = Some(vec![Pair::new("Cookie", "only=this")]);
    let outcome = run(job(&base, own), clients.clone(), sink).await;
    let echoed: serde_json::Value = serde_json::from_str(&outcome.response.unwrap().text()).unwrap();
    assert!(echoed["head"].as_str().unwrap().contains("cookie: only=this\r\n"), "{echoed}");
    clients.jar.clear();
    assert_eq!(clients.jar.all(), []);
}
