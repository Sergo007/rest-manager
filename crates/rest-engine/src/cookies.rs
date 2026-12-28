//! The cookies servers set: kept in a jar the HTTP clients share, sent back to the hosts and
//! paths they are for (RFC 6265), and open to be listed, set and removed by hand or by a script
//! (`pm.cookies`). The caller keeps them between runs: [`Jar::all`] and [`Jar::load`].

use reqwest::Url;
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// The host it is for, lowercase, with no dot before it.
    pub domain: String,
    pub path: String,
    /// When it ends, in seconds of the Unix epoch; `None` for one that set no end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
    /// Sent over `https` only.
    pub secure: bool,
    pub http_only: bool,
    /// For its host alone, and not for the hosts under it: it was set without `Domain`.
    pub host_only: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub same_site: String,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A cookie's date: `Tue, 28 Dec 2027 21:53:43 GMT`, and the older `Tue, 28-Dec-2027 21:53:43 GMT`.
fn date(text: &str) -> Option<i64> {
    let text = text.trim();
    chrono::DateTime::parse_from_rfc2822(text)
        .or_else(|_| chrono::DateTime::parse_from_rfc2822(&text.replace('-', " ")))
        .map(|at| at.timestamp())
        .ok()
}

/// The path a cookie gets when it names none: the folder of the path that set it.
fn folder(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) if at > 0 && path.starts_with('/') => &path[..at],
        _ => "/",
    }
}

/// An address as it is typed: without a scheme it is `http`.
pub fn address(text: &str) -> Option<Url> {
    let text = text.trim();
    let url = if text.contains("://") { Url::parse(text) } else { Url::parse(&format!("http://{text}")) };
    url.ok().filter(|url| url.host_str().is_some())
}

/// A host as a cookie's domain: lowercase, no scheme, port, path or leading dot.
pub fn domain_of(text: &str) -> String {
    let text = text.trim();
    match address(text).and_then(|url| url.host_str().map(str::to_string)) {
        Some(host) if !text.starts_with('.') => host,
        _ => text.trim_start_matches('.').to_lowercase(),
    }
}

impl Cookie {
    /// Reads a cookie as `Set-Cookie` writes it: `name=value; Path=/; Expires=…; HttpOnly`.
    /// Without `Domain` it is for `host` alone; without `Path` its path is `path`.
    pub fn parse(text: &str, host: &str, path: &str) -> Option<Cookie> {
        let mut parts = text.split(';');
        let (name, value) = parts.next()?.split_once('=')?;
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let mut cookie = Cookie {
            name: name.to_string(),
            value: value.trim().to_string(),
            domain: host.trim().trim_start_matches('.').to_lowercase(),
            path: if path.starts_with('/') { path.to_string() } else { "/".to_string() },
            host_only: true,
            ..Default::default()
        };
        let mut max_age = None;
        for part in parts {
            let (key, value) = part.split_once('=').map_or((part.trim(), ""), |(key, value)| (key.trim(), value.trim()));
            match key.to_ascii_lowercase().as_str() {
                "domain" => {
                    let domain = value.trim_start_matches('.').to_lowercase();
                    if !domain.is_empty() {
                        cookie.domain = domain;
                        cookie.host_only = false;
                    }
                }
                "path" if value.starts_with('/') => cookie.path = value.to_string(),
                "expires" => cookie.expires = date(value).or(cookie.expires),
                "max-age" => max_age = value.parse::<i64>().ok().or(max_age),
                "secure" => cookie.secure = true,
                "httponly" => cookie.http_only = true,
                "samesite" => cookie.same_site = value.to_string(),
                _ => {}
            }
        }
        // Max-Age wins over Expires.
        if let Some(seconds) = max_age {
            cookie.expires = Some(now().saturating_add(seconds));
        }
        (!cookie.domain.is_empty()).then_some(cookie)
    }

    /// The cookie as `Set-Cookie` writes it, and as [`Cookie::parse`] reads it back.
    pub fn text(&self) -> String {
        let mut out = format!("{}={}; Path={}", self.name, self.value, self.path);
        if !self.host_only {
            out.push_str(&format!("; Domain={}", self.domain));
        }
        if let Some(at) = self.expires.and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0)) {
            out.push_str(&format!("; Expires={}", at.format("%a, %d %b %Y %H:%M:%S GMT")));
        }
        if self.secure {
            out.push_str("; Secure");
        }
        if self.http_only {
            out.push_str("; HttpOnly");
        }
        if !self.same_site.is_empty() {
            out.push_str(&format!("; SameSite={}", self.same_site));
        }
        out
    }

    pub fn expired(&self) -> bool {
        self.expires.is_some_and(|at| at <= now())
    }

    /// Whether a request to `host` carries it. An IP address is no domain: only itself matches.
    fn for_host(&self, host: &str, named: bool) -> bool {
        host == self.domain || (named && !self.host_only && host.strip_suffix(self.domain.as_str()).is_some_and(|rest| rest.ends_with('.')))
    }

    fn for_path(&self, path: &str) -> bool {
        match path.strip_prefix(self.path.as_str()) {
            Some(rest) => rest.is_empty() || rest.starts_with('/') || self.path.ends_with('/'),
            None => false,
        }
    }

    fn for_url(&self, url: &Url) -> bool {
        let named = url.domain().is_some();
        let host = url.host_str().unwrap_or("").to_lowercase();
        !self.expired() && self.for_host(&host, named) && self.for_path(url.path()) && (!self.secure || url.scheme() == "https")
    }
}

/// The cookies, shared by every request that is sent.
#[derive(Default)]
pub struct Jar {
    list: Mutex<Vec<Cookie>>,
    /// Goes up with every change: who keeps the cookies on disk knows when to write them.
    revision: AtomicU64,
}

impl Jar {
    fn change<T>(&self, f: impl FnOnce(&mut Vec<Cookie>) -> T) -> T {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let before = list.clone();
        let out = f(&mut list);
        if *list != before {
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
        out
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// Every cookie that has not ended, by domain, path and name.
    pub fn all(&self) -> Vec<Cookie> {
        let mut all: Vec<Cookie> = self.list.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|cookie| !cookie.expired()).cloned().collect();
        all.sort_by(|a, b| (&a.domain, &a.path, &a.name).cmp(&(&b.domain, &b.path, &b.name)));
        all
    }

    /// Takes the cookies that were kept from an earlier run, in place of what it holds.
    pub fn load(&self, cookies: Vec<Cookie>) {
        self.change(|list| *list = cookies.into_iter().filter(|cookie| !cookie.expired() && !cookie.name.is_empty() && !cookie.domain.is_empty()).collect());
    }

    /// Puts a cookie in, in place of the one of the same name, domain and path. One that has
    /// ended only takes that one out: it is how a server deletes a cookie.
    pub fn set(&self, cookie: Cookie) {
        self.change(|list| {
            list.retain(|known| !(known.name == cookie.name && known.domain == cookie.domain && known.path == cookie.path));
            if !cookie.expired() {
                list.push(cookie);
            }
        });
    }

    /// Reads a `Set-Cookie` text as the answer of `url` and keeps it. With `root` a cookie that
    /// names no path is for every path (one set by hand), and not for the folder of the address's.
    /// `None` for what is no cookie, or names a domain the address is not of.
    pub fn set_text(&self, text: &str, url: &Url, root: bool) -> Option<Cookie> {
        let host = url.host_str()?.to_lowercase();
        let cookie = Cookie::parse(text, &host, if root { "/" } else { folder(url.path()) })?;
        let named = url.domain().is_some();
        if !cookie.for_host(&host, named) {
            return None;
        }
        self.set(cookie.clone());
        Some(cookie)
    }

    pub fn remove(&self, domain: &str, path: &str, name: &str) {
        self.change(|list| list.retain(|cookie| !(cookie.domain == domain && cookie.path == path && cookie.name == name)));
    }

    pub fn remove_domain(&self, domain: &str) {
        self.change(|list| list.retain(|cookie| cookie.domain != domain));
    }

    /// Takes out the cookies a request to `url` would carry: all of them, or those of one name.
    pub fn remove_for(&self, url: &Url, name: Option<&str>) {
        self.change(|list| list.retain(|cookie| !(cookie.for_url(url) && name.is_none_or(|name| cookie.name == name))));
    }

    pub fn clear(&self) {
        self.change(Vec::clear);
    }

    /// The cookies a request to `url` carries, the longest paths first.
    pub fn for_url(&self, url: &Url) -> Vec<Cookie> {
        let mut found: Vec<Cookie> = self.list.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|cookie| cookie.for_url(url)).cloned().collect();
        found.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then_with(|| a.name.cmp(&b.name)));
        found
    }

    /// The `Cookie` header of a request to `url`.
    pub fn header(&self, url: &Url) -> Option<String> {
        let found = self.for_url(url);
        (!found.is_empty()).then(|| found.iter().map(|cookie| format!("{}={}", cookie.name, cookie.value)).collect::<Vec<_>>().join("; "))
    }
}

impl reqwest::cookie::CookieStore for Jar {
    fn set_cookies(&self, cookie_headers: &mut dyn Iterator<Item = &HeaderValue>, url: &Url) {
        for header in cookie_headers {
            self.set_text(&String::from_utf8_lossy(header.as_bytes()), url, false);
        }
    }

    fn cookies(&self, url: &Url) -> Option<HeaderValue> {
        HeaderValue::from_bytes(self.header(url)?.as_bytes()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        address(text).unwrap()
    }

    #[test]
    fn a_cookie_is_read_as_set_cookie_writes_it_and_written_back() {
        let text = "sid=abc=1; Path=/api; Domain=.Example.com; Expires=Tue, 28 Dec 2027 21:53:43 GMT; Secure; HttpOnly; SameSite=Lax;";
        let cookie = Cookie::parse(text, "api.example.com", "/").unwrap();
        assert_eq!((cookie.name.as_str(), cookie.value.as_str(), cookie.domain.as_str(), cookie.path.as_str()), ("sid", "abc=1", "example.com", "/api"));
        assert_eq!((cookie.expires, cookie.secure, cookie.http_only, cookie.host_only), (Some(1830030823), true, true, false));
        assert_eq!(cookie.text(), "sid=abc=1; Path=/api; Domain=example.com; Expires=Tue, 28 Dec 2027 21:53:43 GMT; Secure; HttpOnly; SameSite=Lax");
        assert_eq!(Cookie::parse(&cookie.text(), "api.example.com", "/"), Some(cookie));

        let plain = Cookie::parse("a=1", "Example.com", "/x").unwrap();
        assert_eq!((plain.domain.as_str(), plain.path.as_str(), plain.host_only, plain.expires), ("example.com", "/x", true, None));
        assert_eq!(plain.text(), "a=1; Path=/x");
        assert_eq!(date("Tue, 28-Dec-2027 21:53:43 GMT"), Some(1830030823));
        assert!(Cookie::parse("a=1; Max-Age=0; Expires=Tue, 28 Dec 2027 21:53:43 GMT", "h", "/").unwrap().expired(), "Max-Age wins");
        assert_eq!(Cookie::parse("no name", "h", "/"), None);
        assert_eq!(Cookie::parse("=1", "h", "/"), None);
    }

    #[test]
    fn a_request_carries_the_cookies_of_its_host_and_path() {
        let jar = Jar::default();
        let from = url("https://api.example.com/v1/login");
        assert!(jar.set_text("host=1", &from, false).is_some());
        assert!(jar.set_text("wide=2; Domain=example.com; Path=/", &from, false).is_some());
        assert!(jar.set_text("deep=3; Path=/v1/users; Secure", &from, false).is_some());
        assert!(jar.set_text("other=4; Domain=evil.com", &from, false).is_none(), "a host sets no cookie for another's domain");
        assert_eq!(jar.all().iter().find(|cookie| cookie.name == "host").unwrap().path, "/v1");

        assert_eq!(jar.header(&url("https://api.example.com/v1/users/7")).as_deref(), Some("deep=3; host=1; wide=2"));
        assert_eq!(jar.header(&url("http://api.example.com/v1/users")).as_deref(), Some("host=1; wide=2"), "a secure one needs https");
        assert_eq!(jar.header(&url("https://api.example.com/v10")).as_deref(), Some("wide=2"), "/v1 is not the start of /v10");
        assert_eq!(jar.header(&url("https://www.example.com/v1")).as_deref(), Some("wide=2"));
        assert_eq!(jar.header(&url("https://notexample.com/")), None);
        assert_eq!(jar.header(&url("https://example.org/")), None);

        // A server takes its cookie back by ending it.
        let revision = jar.revision();
        jar.set_text("host=; Max-Age=0", &from, false);
        assert_eq!(jar.all().len(), 2);
        assert!(jar.revision() > revision);
        jar.remove_for(&url("https://api.example.com/v1/users"), Some("deep"));
        jar.remove_domain("example.com");
        assert_eq!(jar.all(), []);
    }

    #[test]
    fn an_ip_address_is_no_domain() {
        let jar = Jar::default();
        assert!(jar.set_text("a=1; Domain=0.1", &url("http://127.0.0.1:8080/"), true).is_none());
        assert!(jar.set_text("a=1", &url("127.0.0.1:8080/x/y"), true).is_some());
        assert_eq!(jar.header(&url("http://127.0.0.1:9090/")).as_deref(), Some("a=1"), "a port is not part of it");
        assert_eq!(domain_of("https://API.example.com:8443/x"), "api.example.com");
        assert_eq!(domain_of(".Example.com"), "example.com");
    }
}
