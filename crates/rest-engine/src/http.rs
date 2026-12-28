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
    /// The client certificate of the request, its folder or its collection: every request of
    /// the job is sent with it, those of its scripts too, whatever the host.
    pub certificate: Option<Certificate>,
    /// The client certificates by host, for a job that has none of its own.
    pub host_certificates: Vec<HostCertificate>,
}

impl Default for Options {
    fn default() -> Self {
        Options { verify_tls: true, follow_redirects: true, timeout: Duration::ZERO, certificate: None, host_certificates: Vec::new() }
    }
}

/// A client certificate, for a server that asks who is calling (mutual TLS). The files are
/// named by their paths: a certificate and its key as PEM, or both in one PKCS#12 file.
#[derive(Clone, Default, PartialEq)]
pub struct Certificate {
    pub crt: String,
    /// Empty when the certificate's file holds the key too.
    pub key: String,
    /// A `.pfx` or `.p12` file, in place of the two above.
    pub pfx: String,
    /// What the key or the PKCS#12 file is encrypted with.
    pub passphrase: String,
}

impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The passphrase is not for a log.
        f.debug_struct("Certificate").field("crt", &self.crt).field("key", &self.key).field("pfx", &self.pfx).finish_non_exhaustive()
    }
}

impl Certificate {
    /// The file that says which certificate it is: the PKCS#12 file, or the certificate's.
    pub fn file(&self) -> &str {
        if self.pfx.trim().is_empty() { self.crt.trim() } else { self.pfx.trim() }
    }
}

/// A client certificate for the hosts that match: `api.example.com`, `*.example.com`,
/// `localhost:8443`. Without a port it is 443; only `https` addresses match.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostCertificate {
    pub host: String,
    pub certificate: Certificate,
}

/// `*` in the pattern stands for any run of characters.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|skip| glob(rest, &text[skip..])),
        Some((first, rest)) => text.first().is_some_and(|c| c.eq_ignore_ascii_case(first)) && glob(rest, &text[1..]),
    }
}

fn host_matches(pattern: &str, url: &reqwest::Url) -> bool {
    let pattern = pattern.trim();
    let pattern = pattern.split_once("://").map_or(pattern, |(_, rest)| rest);
    let pattern = pattern.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = match pattern.rsplit_once(':') {
        Some((host, port)) if port == "*" || port.parse::<u16>().is_ok() => (host, port),
        _ => (pattern, "443"),
    };
    let port_fits = port == "*" || url.port_or_known_default().is_some_and(|known| port.parse() == Ok(known));
    url.scheme() == "https" && !host.is_empty() && port_fits && glob(host.as_bytes(), url.host_str().unwrap_or("").as_bytes())
}

/// The first certificate of the list whose host is the address's.
pub fn host_certificate<'a>(list: &'a [HostCertificate], address: &str) -> Option<&'a HostCertificate> {
    let address = address.trim();
    let url = reqwest::Url::parse(address).ok().filter(|_| address.contains("://"))?;
    list.iter().find(|entry| host_matches(&entry.host, &url))
}

fn pem(label: &str, der: &[u8]) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = encoded.as_bytes().chunks(64).map(|line| std::str::from_utf8(line).unwrap_or("")).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

async fn read_named(path: &str, what: &str) -> Result<Vec<u8>, String> {
    tokio::fs::read(path.trim()).await.map_err(|e| format!("The client certificate's {what} {} could not be read: {e}", path.trim()))
}

/// A file that is PEM as it is; one that is DER wrapped as PEM under `label`.
fn as_pem(bytes: Vec<u8>, label: &str) -> String {
    match String::from_utf8(bytes) {
        Ok(text) if text.contains("-----BEGIN ") => text,
        Ok(text) => pem(label, text.as_bytes()),
        Err(not_text) => pem(label, not_text.as_bytes()),
    }
}

/// A key that is encrypted (PKCS#8, `BEGIN ENCRYPTED PRIVATE KEY`), opened with the passphrase.
fn decrypted(key: String, passphrase: &str, path: &str) -> Result<String, String> {
    const BEGIN: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----";
    const END: &str = "-----END ENCRYPTED PRIVATE KEY-----";
    if key.contains("Proc-Type: 4,ENCRYPTED") {
        return Err(format!(
            "The key {path} is encrypted the old way (\"Proc-Type: 4,ENCRYPTED\"), which is not read here. Rewrite it once with: openssl pkcs8 -topk8 -in old.key -out new.key"
        ));
    }
    let Some((before, rest)) = key.split_once(BEGIN) else { return Ok(key) };
    let (inside, after) = rest.split_once(END).ok_or_else(|| format!("The key {path} is cut short."))?;
    use base64::Engine;
    let packed: String = inside.chars().filter(|c| !c.is_whitespace()).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(packed).map_err(|_| format!("The key {path} is not PEM."))?;
    let opened = pkcs8::EncryptedPrivateKeyInfoRef::try_from(der.as_slice())
        .map_err(|e| e.to_string())
        .and_then(|info| info.decrypt(passphrase).map_err(|e| e.to_string()))
        .map_err(|e| {
            if passphrase.is_empty() {
                format!("The key {path} is encrypted: give its passphrase.")
            } else {
                format!("The key {path} did not open with the passphrase: {e}")
            }
        })?;
    Ok(format!("{before}{}{after}", pem("PRIVATE KEY", opened.as_bytes())))
}

/// The certificate and its key as one PEM text, which is what the TLS library takes.
async fn identity(certificate: &Certificate) -> Result<Vec<u8>, String> {
    let (crt, key, pfx) = (certificate.crt.trim(), certificate.key.trim(), certificate.pfx.trim());
    for path in [crt, key, pfx] {
        if let Some((_, name)) = postman_collection::vars::find(path).into_iter().next() {
            return Err(format!("The client certificate's file {path} has a variable with no value: {{{{{name}}}}}."));
        }
    }
    if !pfx.is_empty() {
        let bytes = read_named(pfx, "file").await?;
        let store = p12_keystore::KeyStore::from_pkcs12(&bytes, &certificate.passphrase, p12_keystore::Pkcs12ImportPolicy::Relaxed).map_err(|e| {
            format!("The PKCS#12 file {pfx} did not open{}: {e}", if certificate.passphrase.is_empty() { " (it may need its passphrase)" } else { " with the passphrase" })
        })?;
        let (_, chain) = store.private_key_chain().ok_or_else(|| format!("The PKCS#12 file {pfx} holds no private key."))?;
        if chain.certs().is_empty() {
            return Err(format!("The PKCS#12 file {pfx} holds no certificate for its key."));
        }
        let mut text = pem("PRIVATE KEY", chain.key().as_der());
        chain.certs().iter().for_each(|cert| text.push_str(&pem("CERTIFICATE", cert.as_der())));
        return Ok(text.into_bytes());
    }
    if crt.is_empty() {
        return Err("The client certificate names no file: choose a CRT file and its KEY file, or a PFX file.".into());
    }
    let mut text = as_pem(read_named(crt, "file").await?, "CERTIFICATE");
    if !key.is_empty() {
        let key_text = as_pem(read_named(key, "key").await?, "PRIVATE KEY");
        text = format!("{}\n{text}", decrypted(key_text, &certificate.passphrase, key)?);
    } else {
        text = decrypted(text, &certificate.passphrase, crt)?;
        if !text.contains("PRIVATE KEY-----") {
            return Err(format!("The client certificate {crt} has no key: choose its KEY file too."));
        }
    }
    Ok(text.into_bytes())
}

/// The HTTP clients, one for each way of connecting, with the cookies they share.
pub struct Clients {
    jar: Mutex<Arc<reqwest::cookie::Jar>>,
    /// By whether TLS is verified, whether redirects are followed, and the client certificate.
    built: Mutex<HashMap<(bool, bool, Option<Vec<u8>>), reqwest::Client>>,
}

impl Default for Clients {
    fn default() -> Self {
        Clients { jar: Mutex::new(Arc::new(reqwest::cookie::Jar::default())), built: Mutex::default() }
    }
}

impl Clients {
    fn client(&self, options: &Options, identity: Option<Vec<u8>>) -> Result<reqwest::Client, String> {
        let key = (options.verify_tls, options.follow_redirects, identity);
        let mut built = self.built.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = built.get(&key) {
            return Ok(client.clone());
        }
        let jar = self.jar.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut builder = reqwest::Client::builder()
            .cookie_provider(jar)
            .danger_accept_invalid_certs(!options.verify_tls)
            .redirect(if options.follow_redirects { reqwest::redirect::Policy::limited(10) } else { reqwest::redirect::Policy::none() });
        if let Some(pem) = &key.2 {
            let identity = reqwest::Identity::from_pem(pem)
                .map_err(|e| format!("The client certificate could not be used (a certificate and its key, as PEM, are expected): {}", chain(&e)))?;
            builder = builder.identity(identity);
        }
        let client = builder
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
    /// The file of the client certificate the request went with; empty for none.
    pub certificate: String,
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

    // The job's own certificate, or the one its host has; a server reached without TLS asks for none.
    let certificate = (url.scheme() == "https")
        .then(|| options.certificate.as_ref().or_else(|| options.host_certificates.iter().find(|entry| host_matches(&entry.host, &url)).map(|entry| &entry.certificate)))
        .flatten();
    let identity = match certificate {
        Some(certificate) => {
            sent.certificate = certificate.file().to_string();
            Some(identity(certificate).await?)
        }
        None => None,
    };
    let client = clients.client(options, identity)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_certificate_is_for_the_hosts_it_names() {
        let entry = |host: &str| HostCertificate { host: host.into(), certificate: Certificate { crt: host.into(), ..Default::default() } };
        let list = [entry("api.example.com"), entry("*.example.com:8443"), entry("https://Local.test:*/x")];
        let found = |address: &str| host_certificate(&list, address).map(|entry| entry.host.as_str());
        assert_eq!(found("https://API.example.com/v1?a=1"), Some("api.example.com"));
        assert_eq!(found("https://api.example.com:444/"), None, "without a port it is 443");
        assert_eq!(found("https://a.b.example.com:8443/"), Some("*.example.com:8443"));
        assert_eq!(found("https://local.test:9000"), Some("https://Local.test:*/x"));
        assert_eq!(found("http://api.example.com/"), None, "no certificate is shown without TLS");
        assert_eq!(found("api.example.com"), None);
    }

    #[test]
    fn der_is_wrapped_as_pem() {
        assert_eq!(pem("X", &[0u8; 49]).lines().map(str::len).collect::<Vec<_>>(), [17, 64, 4, 15]);
        assert_eq!(as_pem(b"-----BEGIN CERTIFICATE-----\n".to_vec(), "CERTIFICATE"), "-----BEGIN CERTIFICATE-----\n");
        assert!(as_pem(vec![0x30, 0x82, 0xff], "CERTIFICATE").starts_with("-----BEGIN CERTIFICATE-----\nMIL/\n"));
    }
}
