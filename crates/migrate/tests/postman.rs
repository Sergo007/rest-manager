//! The migration from Postman against a server on this machine that answers as its API does.

use migrate::{Event, Known, Sink, postman};
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Answers a few of the API's paths; the first request for the collection `c1` is refused for
/// the request limit, and `c3` does not exist.
async fn server(key: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let refused_once = Arc::new(AtomicUsize::new(0));
    let seen = asked.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let (seen, refused_once) = (seen.clone(), refused_once.clone());
            tokio::spawn(async move {
                let mut bytes = vec![0u8; 8192];
                let read = stream.read(&mut bytes).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&bytes[..read]).to_lowercase();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                seen.lock().unwrap().push(path.clone());
                let collection = |id: &str, name: &str| {
                    serde_json::json!({ "collection": { "info": { "_postman_id": id, "name": name, "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
                        "item": [{ "name": "One", "request": { "method": "GET", "header": [], "url": "https://example.com" } }] } })
                    .to_string()
                };
                let (status, body) = if !head.contains(&format!("x-api-key: {key}")) {
                    ("401 Unauthorized", r#"{"error":{"name":"AuthenticationError","message":"Invalid API Key."}}"#.to_string())
                } else {
                    match path.as_str() {
                        "/workspaces" => ("200 OK", r#"{"workspaces":[{"id":"w1","name":"Mine"},{"id":"w2","name":"Team"}]}"#.to_string()),
                        "/workspaces/w1" => (
                            "200 OK",
                            r#"{"workspace":{"collections":[{"id":"c1","uid":"u-c1","name":"First"},{"id":"c2","uid":"u-c2","name":"Had"}],"environments":[{"id":"e1","uid":"u-e1","name":"Dev"}]}}"#.to_string(),
                        ),
                        "/workspaces/w2" => ("200 OK", r#"{"workspace":{"collections":[{"id":"c3","uid":"u-c3","name":"Gone"},{"id":"c1","uid":"u-c1","name":"First"}]}}"#.to_string()),
                        "/collections" => ("200 OK", r#"{"collections":[{"id":"c1","uid":"u-c1","name":"First"}]}"#.to_string()),
                        "/environments" => ("200 OK", r#"{"environments":[]}"#.to_string()),
                        "/collections/u-c1" if refused_once.fetch_add(1, Ordering::SeqCst) == 0 => ("429 Too Many Requests", "{}".to_string()),
                        "/collections/u-c1" => ("200 OK", collection("c1", "First")),
                        "/environments/u-e1" => ("200 OK", r#"{"environment":{"id":"e1","name":"Dev","values":[{"key":"a","value":"1","enabled":true}]}}"#.to_string()),
                        _ => ("404 Not Found", r#"{"error":{"name":"instanceNotFoundError","message":"We could not find it."}}"#.to_string()),
                    }
                };
                let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    (format!("http://{address}"), asked)
}

fn sink() -> (Sink, Arc<Mutex<Vec<String>>>) {
    let told = Arc::new(Mutex::new(Vec::new()));
    let kept = told.clone();
    let sink: Sink = Arc::new(move |event| {
        kept.lock().unwrap().push(match event {
            Event::Found { workspaces, collections, environments, to_fetch } => format!("found {workspaces} {collections} {environments} {to_fetch}"),
            Event::Collection { data, workspace } => format!("collection {} [{workspace}] {} requests", data.info.name, data.requests().len()),
            Event::Environment { data, workspace } => format!("environment {} [{workspace}] {:?} {:?}", data.name, data.id, data.scope),
            Event::Failed { name, error } => format!("failed {name}: {error}"),
        });
    });
    (sink, told)
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_the_key_sees_is_fetched_once_and_what_is_had_is_not() {
    let (base, asked) = server("pmak-good").await;
    let (sink, told) = sink();
    let known = Known { collections: vec!["c2".into()], environments: Vec::new() };
    postman::fetch_from(&base, " PMAK-good ", known, sink, Duration::from_millis(10)).await.unwrap();
    let told = told.lock().unwrap();
    assert_eq!(told[0], "found 2 3 1 3");
    assert_eq!(told[1], "environment Dev [Mine] Some(\"e1\") Some(\"environment\")");
    assert_eq!(told[2], "collection First [Mine] 1 requests");
    assert_eq!(told[3], "failed Gone: Postman answered 404: We could not find it.");
    assert_eq!(told.len(), 4);
    let asked = asked.lock().unwrap();
    // Refused once for the limit and asked again; the one that is had is never asked for.
    assert_eq!(asked.iter().filter(|path| *path == "/collections/u-c1").count(), 2);
    assert!(!asked.iter().any(|path| path == "/collections/u-c2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_is_refused_ends_it_at_once() {
    let (base, asked) = server("pmak-good").await;
    let (sink, told) = sink();
    let error = postman::fetch_from(&base, "PMAK-wrong", Known::default(), sink.clone(), Duration::from_millis(10)).await.unwrap_err();
    assert!(error.starts_with("Postman does not accept this API key"), "{error}");
    assert_eq!((told.lock().unwrap().len(), asked.lock().unwrap().len()), (0, 1));
    assert!(postman::fetch_from(&base, "  ", Known::default(), sink, Duration::from_millis(10)).await.unwrap_err().starts_with("An API key is needed"));
}
