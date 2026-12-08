//! Postman's account, through its API (`api.getpostman.com`): every collection and environment
//! of every workspace the key sees. Only read; nothing is changed there.
//!
//! The key is made in Postman under Settings → API keys. It is used for these requests and kept
//! nowhere.

use crate::{Event, Known, Sink};
use postman_collection::{Collection, Environment};
use serde_json::Value;
use std::time::Duration;

pub const API: &str = "https://api.getpostman.com";

/// How often a request that was refused for the minute's limit, or by a failing server, is asked again.
const ATTEMPTS: u32 = 6;

struct Api {
    client: reqwest::Client,
    base: String,
    key: String,
    /// The longest wait for the limit to clear; tests make it short.
    patience: Duration,
}

/// A request that failed: `fatal` when no other request can succeed either (a refused key).
struct Refused {
    fatal: bool,
    text: String,
}

impl Api {
    async fn get(&self, path: &str) -> Result<Value, Refused> {
        let told = |text: String| Refused { fatal: false, text };
        for attempt in 1..=ATTEMPTS {
            let sent = self.client.get(format!("{}{path}", self.base)).header("X-Api-Key", &self.key).send().await;
            let answer = match sent {
                Ok(answer) => answer,
                Err(error) if attempt == ATTEMPTS => return Err(told(format!("Postman could not be reached: {error}"))),
                Err(_) => {
                    tokio::time::sleep(self.patience.min(Duration::from_secs(3 * u64::from(attempt)))).await;
                    continue;
                }
            };
            let status = answer.status().as_u16();
            let header = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
            let (left, retry) = (header("x-ratelimit-remaining"), header("retry-after"));
            match status {
                200 => {
                    let text = answer.text().await.map_err(|e| told(format!("Postman's answer stopped arriving: {e}")))?;
                    let body = serde_json::from_str::<Value>(&text).map_err(|e| told(format!("Postman's answer was not JSON: {e}")))?;
                    // Close to the minute's limit: slow down instead of being refused.
                    if left.is_some_and(|left| left < 5) {
                        tokio::time::sleep(self.patience.min(Duration::from_secs(15))).await;
                    }
                    return Ok(body);
                }
                429 | 500 | 502 | 503 | 504 if attempt < ATTEMPTS => {
                    let wait = retry.unwrap_or(if status == 429 { 20 * u64::from(attempt) } else { 3 * u64::from(attempt) });
                    tokio::time::sleep(self.patience.min(Duration::from_secs(wait.min(120)))).await;
                }
                401 | 403 => {
                    return Err(Refused {
                        fatal: status == 401,
                        text: if status == 401 {
                            "Postman does not accept this API key. Make one in Postman under Settings → API keys.".into()
                        } else {
                            "The key may not read this.".into()
                        },
                    });
                }
                _ => {
                    let detail = answer.text().await.unwrap_or_default();
                    let detail = serde_json::from_str::<Value>(&detail)
                        .ok()
                        .and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_else(|| detail.chars().take(200).collect());
                    return Err(told(format!("Postman answered {status}: {detail}")));
                }
            }
        }
        Err(told("Postman kept refusing for its request limit.".into()))
    }
}

/// One thing the account lists.
struct Listed {
    /// The id the file itself carries (`info._postman_id`, an environment's `id`).
    id: String,
    /// The id the API fetches it by.
    uid: String,
    name: String,
    workspace: String,
}

fn listed(entries: Option<&Value>, workspace: &str, into: &mut Vec<Listed>) {
    for entry in entries.and_then(Value::as_array).into_iter().flatten() {
        let text = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        let (id, uid) = (text("id"), text("uid"));
        let uid = if uid.is_empty() { id.clone() } else { uid };
        if !uid.is_empty() && !into.iter().any(|known| known.uid == uid) {
            into.push(Listed { id, uid, name: text("name"), workspace: workspace.to_string() });
        }
    }
}

/// Fetches everything the key sees and `known` does not have, telling `sink` as it goes.
/// The error is of the whole: a key that is refused, an account that cannot be listed.
pub async fn fetch(key: &str, known: Known, sink: Sink) -> Result<(), String> {
    fetch_from(API, key, known, sink, Duration::from_secs(120)).await
}

/// [`fetch`] from another address, for a test's server.
pub async fn fetch_from(base: &str, key: &str, known: Known, sink: Sink, patience: Duration) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("An API key is needed: make one in Postman under Settings → API keys.".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .user_agent(concat!("rest-manager/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("The HTTP client could not start: {e}"))?;
    let api = Api { client, base: base.trim_end_matches('/').to_string(), key: key.to_string(), patience };

    let (mut collections, mut environments) = (Vec::new(), Vec::new());
    let workspaces = api.get("/workspaces").await.map_err(|refused| refused.text)?;
    let workspaces: Vec<(String, String)> = workspaces
        .get("workspaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|w| Some((w.get("id")?.as_str()?.to_string(), w.get("name").and_then(Value::as_str).unwrap_or_default().to_string())))
        .collect();
    for (id, name) in &workspaces {
        match api.get(&format!("/workspaces/{id}")).await {
            Ok(detail) => {
                listed(detail.pointer("/workspace/collections"), name, &mut collections);
                listed(detail.pointer("/workspace/environments"), name, &mut environments);
            }
            Err(refused) if refused.fatal => return Err(refused.text),
            Err(refused) => sink(Event::Failed { name: format!("workspace {name}"), error: refused.text }),
        }
    }
    // What the account lists outside of the workspaces that could be read.
    for (path, field, into) in [("/collections", "collections", &mut collections), ("/environments", "environments", &mut environments)] {
        match api.get(path).await {
            Ok(list) => listed(list.get(field), "", into),
            Err(refused) if refused.fatal => return Err(refused.text),
            Err(_) => {}
        }
    }

    let has = |ids: &[String], item: &Listed| ids.iter().any(|id| !id.is_empty() && (*id == item.id || *id == item.uid));
    let found = (collections.len(), environments.len());
    collections.retain(|item| !has(&known.collections, item));
    environments.retain(|item| !has(&known.environments, item));
    sink(Event::Found {
        workspaces: workspaces.len(),
        collections: found.0,
        environments: found.1,
        to_fetch: collections.len() + environments.len(),
    });

    // The environments first: they are small, and a request is of little use without its variables.
    for item in environments {
        let fetched = api.get(&format!("/environments/{}", item.uid)).await;
        match fetched.map_err(|refused| refused.text).and_then(|body| Environment::from_json(&body.to_string()).map_err(|e| e.to_string())) {
            Ok(mut data) => {
                if data.id.is_none() {
                    data.id = Some(item.id.clone());
                }
                data.scope.get_or_insert_with(|| "environment".into());
                sink(Event::Environment { data, workspace: item.workspace });
            }
            Err(error) => sink(Event::Failed { name: item.name, error }),
        }
    }
    for item in collections {
        let fetched = api.get(&format!("/collections/{}", item.uid)).await;
        match fetched.map_err(|refused| refused.text).and_then(|body| Collection::from_json(&body.to_string()).map_err(|e| e.to_string())) {
            Ok(mut data) => {
                if data.info.postman_id.is_none() {
                    data.info.postman_id = Some(item.id.clone());
                }
                sink(Event::Collection { data: Box::new(data), workspace: item.workspace });
            }
            Err(error) => sink(Event::Failed { name: item.name, error }),
        }
    }
    Ok(())
}
