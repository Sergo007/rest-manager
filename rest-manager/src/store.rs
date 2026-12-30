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
//! git, or edited by hand, or by another program, while the app is open too: [`changed`] tells
//! which files are not as the app last read or wrote them, and those are read again.

use crate::theme::Appearance;
use postman_collection::{Collection, Environment, Request};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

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
    std::fs::rename(&beside, path).map_err(told)?;
    // What the app wrote itself is not a change made elsewhere.
    see(path);
    Ok(())
}

/// What tells a file from what it was: when it was last written, and its size.
type Stamp = (SystemTime, u64);

/// The files as the app last read or wrote them.
static SEEN: Mutex<Option<HashMap<PathBuf, Stamp>>> = Mutex::new(None);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn seen<R>(f: impl FnOnce(&mut HashMap<PathBuf, Stamp>) -> R) -> R {
    f(SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// Notes a file as it is now. Before it is read: what is written to it meanwhile is seen later.
fn see(path: &Path) {
    let now = stamp(path);
    seen(|known| match now {
        Some(now) => known.insert(path.to_path_buf(), now),
        None => known.remove(path),
    });
}

/// The files that are not as the app last read or wrote them.
#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    /// Collections' files that are new or were written to.
    pub collections: Vec<PathBuf>,
    pub environments: Vec<PathBuf>,
    pub globals: bool,
    /// Files of collections and environments that are no longer there.
    pub gone: Vec<PathBuf>,
}

impl Changed {
    pub fn is_empty(&self) -> bool {
        self.collections.is_empty() && self.environments.is_empty() && !self.globals && self.gone.is_empty()
    }
}

/// A file that is being written is left for the next look: it is read when it is whole.
const SETTLED: Duration = Duration::from_millis(300);

/// Looks at the folder: only at the files' dates and sizes, so it is cheap enough to do every
/// second. With `all`, every file there is counts as changed: the person asked to read them again.
pub fn changed(all: bool) -> Changed {
    changed_in(&home(), all)
}

fn changed_in(home: &Path, all: bool) -> Changed {
    let (collections, environments, globals) = (home.join("collections"), home.join("environments"), home.join("globals.postman_globals.json"));
    let differs = |path: &PathBuf| {
        let Some(now) = stamp(path) else { return false };
        // A date ahead of the clock is not waited for.
        let settled = now.0.elapsed().map_or(true, |age| age >= SETTLED);
        all || (settled && seen(|known| known.get(path) != Some(&now)))
    };
    let mut out = Changed {
        collections: files(&collections, ".json").into_iter().filter(differs).collect(),
        environments: files(&environments, ".json").into_iter().filter(differs).collect(),
        globals: differs(&globals),
        gone: Vec::new(),
    };
    seen(|known| {
        known.retain(|path, _| {
            let kept = path.parent().is_some_and(|folder| folder == collections || folder == environments);
            if kept && !path.exists() {
                out.gone.push(path.clone());
                return false;
            }
            true
        });
    });
    out.gone.sort();
    out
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

/// Reads a collection's file, and notes it as read: one that cannot be read is not tried again
/// until it is written to.
pub fn collection(path: &Path) -> Result<Collection, String> {
    see(path);
    std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|text| Collection::from_json(&text).map_err(|e| e.to_string()))
        .map_err(|error| format!("{}: {error}", path.display()))
}

pub fn environment(path: &Path) -> Result<Environment, String> {
    see(path);
    std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|text| Environment::from_json(&text).map_err(|e| e.to_string()))
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The collections on disk, by name, and what could not be read of them.
pub fn collections() -> (Vec<(PathBuf, Collection)>, Vec<String>) {
    let mut out = Vec::new();
    let mut failed = Vec::new();
    for path in files(&home().join("collections"), ".json") {
        match collection(&path) {
            Ok(collection) => out.push((path, collection)),
            Err(error) => failed.push(error),
        }
    }
    out.sort_by_key(|(_, collection)| collection.info.name.to_lowercase());
    (out, failed)
}

pub fn environments() -> (Vec<(PathBuf, Environment)>, Vec<String>) {
    let mut out = Vec::new();
    let mut failed = Vec::new();
    for path in files(&home().join("environments"), ".json") {
        match environment(&path) {
            Ok(environment) => out.push((path, environment)),
            Err(error) => failed.push(error),
        }
    }
    out.sort_by_key(|(_, environment)| environment.name.to_lowercase());
    (out, failed)
}

pub fn globals() -> Environment {
    see(&globals_path());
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
    /// The tree's filter looks at the names of the collections alone, not at what is in them.
    pub filter_collections: bool,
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
            filter_collections: true,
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

    #[test]
    fn files_written_elsewhere_are_told_from_the_app_s_own() {
        let home = std::env::temp_dir().join(format!("rest-manager-test-changed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let file = home.join("collections").join(format!("A{COLLECTION}"));
        // The app's own write is no change.
        write(&file, r#"{"info":{"name":"A","schema":""},"item":[]}"#).unwrap();
        assert!(changed_in(&home, false).is_empty());
        // Another program's is, once the file is settled; and it is one until the file is read.
        std::fs::write(&file, r#"{"info":{"name":"A more","schema":""},"item":[]}"#).unwrap();
        assert!(changed_in(&home, false).is_empty());
        std::thread::sleep(SETTLED + Duration::from_millis(50));
        assert_eq!(changed_in(&home, false).collections, vec![file.clone()]);
        assert_eq!(collection(&file).unwrap().info.name, "A more");
        assert!(changed_in(&home, false).is_empty());
        // Asked for all, every file is read again.
        assert_eq!(changed_in(&home, true).collections, vec![file.clone()]);
        // A new file, and one that is gone.
        let other = home.join("environments").join(format!("E{ENVIRONMENT}"));
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, r#"{"name":"E","values":[]}"#).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::thread::sleep(SETTLED + Duration::from_millis(50));
        let found = changed_in(&home, false);
        assert_eq!((found.environments, found.gone), (vec![other], vec![file]));
        assert!(changed_in(&home, false).gone.is_empty());
        let _ = std::fs::remove_dir_all(home);
    }
}
