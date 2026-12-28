//! What is kept on disk, in the config folder (`rest-manager/`, or `REST_MANAGER_HOME`):
//!
//! ```text
//! collections/*.postman_collection.json     each a Postman collection v2.1, as Postman exports it
//! environments/*.postman_environment.json   each a Postman environment
//! globals.postman_globals.json              the global variables
//! settings.json                             the look, the open tabs, how requests are sent, the client certificates by host
//! history.json                              the last requests that were sent
//! cookies.json                              the cookies servers set, and those added by hand or by a script
//! ```
//!
//! The collections and environments are Postman's own files: they can be opened there, kept in
//! git, or edited by hand while the app is closed.

use crate::theme::Appearance;
use postman_collection::{Collection, Environment, Request};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const COLLECTION: &str = ".postman_collection.json";
const ENVIRONMENT: &str = ".postman_environment.json";
/// Requests kept in the history.
const HISTORY: usize = 200;

pub fn home() -> PathBuf {
    match std::env::var_os("REST_MANAGER_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("rest-manager"),
    }
}

/// A name as a file's: what a file system may refuse is taken out.
fn slug(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    if cleaned.is_empty() { "untitled".into() } else { cleaned.chars().take(80).collect() }
}

/// A path in `dir` for a new file named after `name`, that no file has yet.
fn fresh(dir: &Path, name: &str, suffix: &str) -> PathBuf {
    let base = slug(name);
    let mut path = dir.join(format!("{base}{suffix}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base} {n}{suffix}"));
        n += 1;
    }
    path
}

/// Writes a file whole or not at all: to a file beside it, then renamed over it.
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    let told = |e: std::io::Error| format!("{} could not be written: {e}", path.display());
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(told)?;
    }
    let beside = path.with_extension("json.part");
    std::fs::write(&beside, text).map_err(told)?;
    std::fs::rename(&beside, path).map_err(told)
}

fn files(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(suffix)))
        .collect();
    paths.sort();
    paths
}

pub fn collection_path(name: &str) -> PathBuf {
    fresh(&home().join("collections"), name, COLLECTION)
}

pub fn environment_path(name: &str) -> PathBuf {
    fresh(&home().join("environments"), name, ENVIRONMENT)
}

pub fn globals_path() -> PathBuf {
    home().join("globals.postman_globals.json")
}

/// The collections on disk, by name, and what could not be read of them.
pub fn collections() -> (Vec<(PathBuf, Collection)>, Vec<String>) {
    let mut out = Vec::new();
    let mut failed = Vec::new();
    for path in files(&home().join("collections"), ".json") {
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| Collection::from_json(&text).map_err(|e| e.to_string())) {
            Ok(collection) => out.push((path, collection)),
            Err(error) => failed.push(format!("{}: {error}", path.display())),
        }
    }
    out.sort_by_key(|(_, collection)| collection.info.name.to_lowercase());
    (out, failed)
}

pub fn environments() -> (Vec<(PathBuf, Environment)>, Vec<String>) {
    let mut out = Vec::new();
    let mut failed = Vec::new();
    for path in files(&home().join("environments"), ".json") {
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| Environment::from_json(&text).map_err(|e| e.to_string())) {
            Ok(environment) => out.push((path, environment)),
            Err(error) => failed.push(format!("{}: {error}", path.display())),
        }
    }
    out.sort_by_key(|(_, environment)| environment.name.to_lowercase());
    (out, failed)
}

pub fn globals() -> Environment {
    std::fs::read_to_string(globals_path())
        .ok()
        .and_then(|text| Environment::from_json(&text).ok())
        .unwrap_or_else(|| {
            let mut globals = Environment::new("Globals");
            globals.scope = Some("globals".into());
            globals
        })
}

/// A tab that was open: the collection's file and the item's place in its tree.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab {
    pub file: String,
    /// The index at every level; empty for the collection itself.
    pub place: Vec<usize>,
}

/// The part of a request, a folder or a collection that was last looked at, shown again when
/// it is opened.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedView {
    pub file: String,
    /// The index at every level; empty for the collection itself.
    pub place: Vec<usize>,
    /// The section's name, as [`crate::tab::Section::name`] gives it.
    pub section: String,
    /// The Scripts section showed the post-response script.
    pub post: bool,
}

/// A client certificate for the hosts that match: `api.example.com`, `*.example.com`,
/// `localhost:8443`. The files are named by their paths.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostCert {
    pub host: String,
    pub crt: String,
    pub key: String,
    pub pfx: String,
    pub passphrase: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub sidebar_width: f32,
    /// The part of the page the request takes, the response having the rest.
    pub split: f32,
    pub console_open: bool,
    pub console_height: f32,
    /// The file of the environment in use; empty for none.
    pub environment: String,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    /// The sections last looked at, for what is not shown at its first one.
    pub views: Vec<SavedView>,
    /// The collections whose trees are open, by file.
    pub expanded: Vec<String>,
    pub verify_tls: bool,
    pub follow_redirects: bool,
    /// Seconds a request may take; 0 for no limit.
    pub timeout: u64,
    /// The client certificates by host, for a request whose collection and folders name none.
    pub certificates: Vec<HostCert>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::default(),
            sidebar_width: 300.,
            split: 0.45,
            console_open: false,
            console_height: 220.,
            environment: String::new(),
            tabs: Vec::new(),
            active: 0,
            views: Vec::new(),
            expanded: Vec::new(),
            verify_tls: true,
            follow_redirects: true,
            timeout: 0,
            certificates: Vec::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(home().join("settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Best effort: a settings file that cannot be written is not worth an error on screen.
    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = write(&home().join("settings.json"), &text);
        }
    }
}

/// A request that was sent: enough to see what it was and to send it again. It is the request
/// as it was edited, its variables not filled in: what a script fetched (a token) is not kept.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    /// When, as RFC 3339.
    pub at: String,
    pub name: String,
    /// The address that was asked, variables filled in.
    pub url: String,
    /// The status code; 0 when there was no answer.
    pub code: u16,
    pub ms: u64,
    pub request: Request,
}

pub fn history() -> Vec<Past> {
    std::fs::read_to_string(home().join("history.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save_history(history: &mut Vec<Past>) {
    history.truncate(HISTORY);
    if let Ok(text) = serde_json::to_string(history) {
        let _ = write(&home().join("history.json"), &text);
    }
}

/// The cookies of the last run.
pub fn cookies() -> Vec<rest_engine::Cookie> {
    std::fs::read_to_string(home().join("cookies.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Best effort, as the settings are: they hold what signs a session in, and are this machine's.
pub fn save_cookies(cookies: &[rest_engine::Cookie]) {
    if let Ok(text) = serde_json::to_string_pretty(cookies) {
        let _ = write(&home().join("cookies.json"), &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_file_names_that_are_free() {
        assert_eq!(slug("  athena/client: proxy? "), "athena-client- proxy-");
        assert_eq!(slug("..."), "untitled");
        let dir = std::env::temp_dir().join(format!("rest-manager-test-{}", std::process::id()));
        let first = fresh(&dir, "A", COLLECTION);
        write(&first, "{}").unwrap();
        let second = fresh(&dir, "A", COLLECTION);
        assert_eq!(second.file_name().unwrap().to_str().unwrap(), "A 2.postman_collection.json");
        assert_eq!(files(&dir, ".json"), vec![first]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
