//! The request on the network: a [`Wire`] with its variables filled in goes out through reqwest,
//! and what was sent and what came back are told.

use crate::{Field, Wire};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Refuse a server whose certificate does not verify.
    pub verify_tls: bool,
    pub follow_redirects: bool,
    /// How long the whole exchange may take; zero for as long as it takes.
    pub timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options { verify_tls: true, follow_redirects: true, timeout: Duration::ZERO }
    }
}

/// The HTTP clients, one for each way of connecting, with the cookies they share.
pub struct Clients {
    jar: Mutex<Arc<reqwest::cookie::Jar>>,
    built: Mutex<HashMap<(bool, bool), reqwest::Client>>,
}

impl Default for Clients {
    fn default() -> Self {
        Clients { jar: Mutex::new(Arc::new(reqwest::cookie::Jar::default())), built: Mutex::default() }
    }
}

impl Clients {
    fn client(&self, options: &Options) -> Result<reqwest::Client, String> {
        let key = (options.verify_tls, options.follow_redirects);
        let mut built = self.built.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = built.get(&key) {
            return Ok(client.clone());
        }
        let jar = self.jar.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let client = reqwest::Client::builder()
            .cookie_provider(jar)
            .danger_accept_invalid_certs(!options.verify_tls)
            .redirect(if options.follow_redirects { reqwest::redirect::Policy::limited(10) } else { reqwest::redirect::Policy::none() })
            .build()
            .map_err(|e| format!("The HTTP client could not start: {}", chain(&e)))?;
        built.insert(key, client.clone());
        Ok(client)
    }

    /// Forgets every cookie the servers set.
    pub fn clear_cookies(&self) {
        *self.jar.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(reqwest::cookie::Jar::default());
        self.built.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// What went out, for the console and the response's Request tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sent {
    pub method: String,
    pub url: String,
    /// The headers this program set. The connection's own (`Host`, `Content-Length`,
    /// `Accept-Encoding`) are added below it.
    pub headers: Vec<(String, String)>,
    /// The body as text, or what it is (`a file of 3 MB`).
    pub body: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Response {
    pub code: u16,
    /// `OK`, `Not Found`.
    pub reason: String,
    /// `HTTP/1.1`, `HTTP/2.0`.
    pub version: String,
    /// The address that answered, after redirects.
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// The body, decompressed.
    pub body: Arc<Vec<u8>>,
    pub time: Duration,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The media type without its parameters, lowercase: `application/json`.
    pub fn media_type(&self) -> String {
        self.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase()
    }
}

/// An error with what caused it: reqwest's own message names only the URL.
fn chain(error: &dyn std::error::Error) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(inner) = source {
        let text = inner.to_string();
        if !parts.iter().any(|known| known.contains(&text)) {
            parts.push(text);
        }
        source = inner.source();
    }
    parts.join(": ")
}

/// The `Content-Type` of a raw body written in `language`.
fn content_type(language: &str) -> &'static str {
    match language {
        "json" => "application/json",
        "xml" => "application/xml",
        "html" => "text/html",
        "javascript" => "application/javascript",
        _ => "text/plain",
    }
}

fn size(bytes: usize) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.),
        b => format!("{:.1} MB", b as f64 / 1024. / 1024.),
    }
}

async fn read_file(path: &str) -> Result<(Vec<u8>, String), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("No file is chosen for the body.".into());
    }
    let bytes = tokio::fs::read(path).await.map_err(|e| format!("The file {path} could not be read: {e}"))?;
    let name = std::path::Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((bytes, name))
}

/// Sends the request. Variables must be filled in already: one that is left is an error here.
pub async fn send(wire: &Wire, options: &Options, clients: &Clients) -> (Sent, Result<Response, String>) {
    let mut sent = Sent { method: wire.method.clone(), url: wire.url.trim().to_string(), ..Default::default() };
    let result = exchange(wire, options, clients, &mut sent).await;
    (sent, result)
}

async fn exchange(wire: &Wire, options: &Options, clients: &Clients, sent: &mut Sent) -> Result<Response, String> {
    let address = wire.url.trim();
    if address.is_empty() {
        return Err("The request has no address.".into());
    }
    // A variable with no value in the query is sent as it is written, as Postman sends it; in the
    // host or the path it leaves no address to send to.
    let before_query = address.split(['?', '#']).next().unwrap_or(address);
    let unset: Vec<&str> = postman_collection::vars::find(before_query).into_iter().map(|(_, name)| name).collect();
    if !unset.is_empty() {
        return Err(format!(
            "The address has {} with no value: {}. Set {} in the environment or the collection.",
            if unset.len() == 1 { "a variable" } else { "variables" },
            unset.iter().map(|name| format!("{{{{{name}}}}}")).collect::<Vec<_>>().join(", "),
            if unset.len() == 1 { "it" } else { "them" },
        ));
    }
    let address = if address.contains("://") { address.to_string() } else { format!("http://{address}") };
    let url = reqwest::Url::parse(&address).map_err(|e| format!("{address} is not an address: {e}"))?;
    sent.url = url.to_string();
    let method = reqwest::Method::from_bytes(wire.method.as_bytes()).map_err(|_| format!("{} is not an HTTP method.", wire.method))?;

    let mut headers = reqwest::header::HeaderMap::new();
    for Field { key, value, .. } in &wire.headers {
        let name = reqwest::header::HeaderName::from_bytes(key.trim().as_bytes())
            .map_err(|_| format!("\"{key}\" cannot be a header's name."))?;
        let value = reqwest::header::HeaderValue::from_str(value.trim())
            .map_err(|_| format!("The value of the header {key} has characters a header cannot carry."))?;
        headers.append(name, value);
        sent.headers.push((key.trim().to_string(), value_text(headers.get_all(key.trim()).iter().last())));
    }
    default(&mut headers, sent, "user-agent", concat!("rest-manager/", env!("CARGO_PKG_VERSION")));
    default(&mut headers, sent, "accept", "*/*");

    let client = clients.client(options)?;
    let mut builder = client.request(method, url);
    let body = &wire.body;
    match body.mode.as_str() {
        "raw" => {
            // A body that is only blank is not sent, and claims no type.
            if !body.raw.is_empty() {
                default(&mut headers, sent, "content-type", content_type(&body.language));
                sent.body = body.raw.clone();
                builder = builder.body(body.raw.clone());
            }
        }
        "urlencoded" => {
            let mut encoded = String::new();
            for field in &body.fields {
                if !encoded.is_empty() {
                    encoded.push('&');
                }
                form_encode(&field.key, &mut encoded);
                encoded.push('=');
                form_encode(&field.value, &mut encoded);
            }
            default(&mut headers, sent, "content-type", "application/x-www-form-urlencoded");
            sent.body = encoded.clone();
            builder = builder.body(encoded);
        }
        "formdata" => {
            let mut form = reqwest::multipart::Form::new();
            let mut lines = Vec::new();
            for field in &body.fields {
                if field.kind == "file" {
                    let (bytes, name) = read_file(&field.src).await?;
                    lines.push(format!("{}: file {name} ({})", field.key, size(bytes.len())));
                    form = form.part(field.key.clone(), reqwest::multipart::Part::bytes(bytes).file_name(name));
                } else {
                    lines.push(format!("{}: {}", field.key, field.value));
                    form = form.text(field.key.clone(), field.value.clone());
                }
            }
            // reqwest writes the type with the boundary it chose; one set by hand would not match it.
            headers.remove("content-type");
            sent.headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
            sent.headers.push(("content-type".into(), format!("multipart/form-data; boundary={}", form.boundary())));
            sent.body = lines.join("\n");
            builder = builder.headers(std::mem::take(&mut headers)).multipart(form);
        }
        "file" => {
            let (bytes, name) = read_file(&body.raw).await?;
            default(&mut headers, sent, "content-type", "application/octet-stream");
            sent.body = format!("file {name} ({})", size(bytes.len()));
            builder = builder.body(bytes);
        }
        "graphql" => {
            let variables = match body.variables.trim() {
                "" => serde_json::Value::Object(Default::default()),
                text => serde_json::from_str(text).map_err(|e| format!("The GraphQL variables are not JSON: {e}"))?,
            };
            let text = serde_json::json!({ "query": body.raw, "variables": variables }).to_string();
            default(&mut headers, sent, "content-type", "application/json");
            sent.body = text.clone();
            builder = builder.body(text);
        }
        _ => {}
    }
    builder = builder.headers(headers);
    if !options.timeout.is_zero() {
        builder = builder.timeout(options.timeout);
    }

    let started = Instant::now();
    let answer = builder.send().await.map_err(|e| explain(&e, options))?;
    let (status, version, final_url) = (answer.status(), answer.version(), answer.url().to_string());
    let headers: Vec<(String, String)> =
        answer.headers().iter().map(|(name, value)| (name.as_str().to_string(), value_text(Some(value)))).collect();
    let bytes = answer.bytes().await.map_err(|e| format!("The answer's body stopped arriving: {}", chain(&e)))?;
    Ok(Response {
        code: status.as_u16(),
        reason: status.canonical_reason().unwrap_or("").to_string(),
        version: format!("{version:?}"),
        url: final_url,
        headers,
        body: Arc::new(bytes.to_vec()),
        time: started.elapsed(),
    })
}

/// Sets a header the request does not have.
fn default(headers: &mut reqwest::header::HeaderMap, sent: &mut Sent, name: &'static str, value: &str) {
    if !headers.contains_key(name) {
        if let Ok(value) = reqwest::header::HeaderValue::from_str(value) {
            sent.headers.push((name.to_string(), value_text(Some(&value))));
            headers.insert(name, value);
        }
    }
}

/// `application/x-www-form-urlencoded`: a space is `+`, everything but letters, digits and
/// `*-._` is a percent and two hex digits.
fn form_encode(text: &str, out: &mut String) {
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(byte as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
}

fn value_text(value: Option<&reqwest::header::HeaderValue>) -> String {
    value.map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned()).unwrap_or_default()
}

/// A transport error for the person who sent the request.
fn explain(error: &reqwest::Error, options: &Options) -> String {
    let detail = chain(error);
    if error.is_timeout() {
        format!("No answer in {} s: {detail}", options.timeout.as_secs())
    } else if error.is_connect() {
        format!("Could not connect: {detail}")
    } else if detail.contains("certificate") && options.verify_tls {
        format!("{detail}. If the server's certificate is self-signed, turn off \"Verify TLS certificates\" in the status bar.")
    } else {
        detail
    }
}
