//! curl's command line: a request written as one, and one read into a request.

use postman_collection::{Auth, Body, Pair, Request, vars::Scopes};
use rest_engine::Wire;

/// A word quoted for a POSIX shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The request as a curl command. Variables that have values are filled in; the scripts are
/// not run, so what they would add (a token) is not there.
pub fn write(request: &Request, auth: Option<&Auth>, certificate: Option<&rest_engine::Certificate>, scopes: &Scopes) -> String {
    let fill = |text: &str| scopes.fill(text);
    let mut wire = Wire::of(request);
    wire.uncomment();
    let variables: Vec<(String, String)> = wire.path_variables.iter().map(|field| (field.key.clone(), fill(&field.value))).collect();
    let address = postman_collection::url::with_path_variables(&wire.url, |name| {
        variables.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
    });
    let mut parts = vec![format!("curl -X {} {}", wire.method, quoted(&fill(&address)))];
    if let Some(auth) = auth {
        let param = |name: &str| fill(&auth.param(name));
        match auth.kind().as_str() {
            "bearer" => wire.headers.push(rest_engine::Field::new("Authorization", format!("Bearer {}", param("token")))),
            "basic" => parts.push(format!("-u {}", quoted(&format!("{}:{}", param("username"), param("password"))))),
            "apikey" if param("in") != "query" => wire.headers.push(rest_engine::Field::new(param("key"), param("value"))),
            _ => {}
        }
    }
    for header in &wire.headers {
        parts.push(format!("-H {}", quoted(&format!("{}: {}", fill(&header.key), fill(&header.value)))));
    }
    let has_type = wire.headers.iter().any(|header| header.key.eq_ignore_ascii_case("content-type"));
    match wire.body.mode.as_str() {
        "raw" if !wire.body.raw.is_empty() => {
            if !has_type && wire.body.language == "json" {
                parts.push("-H 'Content-Type: application/json'".into());
            }
            parts.push(format!("--data-raw {}", quoted(&fill(&wire.body.raw))));
        }
        "urlencoded" => {
            for field in &wire.body.fields {
                parts.push(format!("--data-urlencode {}", quoted(&format!("{}={}", fill(&field.key), fill(&field.value)))));
            }
        }
        "formdata" => {
            for field in &wire.body.fields {
                let value = if field.kind == "file" { format!("@{}", fill(&field.src)) } else { fill(&field.value) };
                parts.push(format!("-F {}", quoted(&format!("{}={value}", fill(&field.key)))));
            }
        }
        "file" => parts.push(format!("--data-binary {}", quoted(&format!("@{}", fill(&wire.body.raw))))),
        "graphql" => {
            let variables = serde_json::from_str::<serde_json::Value>(&fill(&wire.body.variables)).unwrap_or(serde_json::json!({}));
            let text = serde_json::json!({ "query": fill(&wire.body.raw), "variables": variables }).to_string();
            if !has_type {
                parts.push("-H 'Content-Type: application/json'".into());
            }
            parts.push(format!("--data-raw {}", quoted(&text)));
        }
        _ => {}
    }
    if let Some(certificate) = certificate {
        let with_pass = |path: &str| if certificate.passphrase.is_empty() { path.to_string() } else { format!("{path}:{}", certificate.passphrase) };
        if !certificate.pfx.trim().is_empty() {
            parts.push(format!("--cert-type P12 --cert {}", quoted(&with_pass(certificate.pfx.trim()))));
        } else {
            parts.push(format!("--cert {}", quoted(&with_pass(certificate.crt.trim()))));
            if !certificate.key.trim().is_empty() {
                parts.push(format!("--key {}", quoted(certificate.key.trim())));
            }
        }
    }
    parts.join(" \\\n  ")
}

/// The words of a command line, as a shell splits them: quotes, backslashes, lines joined by `\`.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        break;
                    }
                    word.push(inner);
                }
            }
            '"' => {
                started = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(escaped @ ('"' | '\\' | '$' | '`')) => word.push(escaped),
                            Some('\n') => {}
                            Some(other) => {
                                word.push('\\');
                                word.push(other);
                            }
                            None => {}
                        },
                        inner => word.push(inner),
                    }
                }
            }
            // `$'…'`: the quoting browsers' "Copy as cURL" uses for bodies with escapes.
            '$' if chars.peek() == Some(&'\'') => {
                started = true;
                chars.next();
                while let Some(inner) = chars.next() {
                    match inner {
                        '\'' => break,
                        '\\' => match chars.next() {
                            Some('n') => word.push('\n'),
                            Some('r') => word.push('\r'),
                            Some('t') => word.push('\t'),
                            Some(other) => word.push(other),
                            None => {}
                        },
                        inner => word.push(inner),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some('\r') => {
                    chars.next_if_eq(&'\n');
                }
                Some(escaped) => {
                    started = true;
                    word.push(escaped);
                }
            },
            c if c.is_whitespace() => {
                if started || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => word.push(c),
        }
    }
    if started || !word.is_empty() {
        out.push(word);
    }
    out
}

/// Reads a curl command into a request; `None` when it names no address.
pub fn parse(command: &str) -> Option<Request> {
    let mut words = words(command.trim()).into_iter();
    if words.next().as_deref() != Some("curl") {
        return None;
    }
    let (mut method, mut address) = (None::<String>, None::<String>);
    let mut headers: Vec<Pair> = Vec::new();
    let (mut data, mut form, mut encoded): (Vec<String>, Vec<Pair>, Vec<Pair>) = (Vec::new(), Vec::new(), Vec::new());
    let mut get = false;
    let mut user = None::<String>;
    let (mut cert, mut cert_key, mut cert_type, mut cert_pass) = (None::<String>, String::new(), String::new(), None::<String>);
    while let Some(word) = words.next() {
        // `-XPOST`, `-HName: v`, `--header=Name: v`.
        let (flag, mut attached) = match word.as_str() {
            long if long.starts_with("--") => match long.split_once('=') {
                Some((flag, value)) => (flag.to_string(), Some(value.to_string())),
                None => (long.to_string(), None),
            },
            short if short.starts_with('-') && short.len() > 2 && matches!(&short[..2], "-X" | "-H" | "-d" | "-F" | "-u" | "-A" | "-e" | "-b") => {
                (short[..2].to_string(), Some(short[2..].to_string()))
            }
            other => (other.to_string(), None),
        };
        let mut value = || attached.take().or_else(|| words.next()).unwrap_or_default();
        match flag.as_str() {
            "-X" | "--request" => method = Some(value().to_uppercase()),
            "-H" | "--header" => {
                let line = value();
                let (key, text) = line.split_once(':').unwrap_or((&line, ""));
                headers.push(Pair::new(key.trim(), text.trim()));
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" | "--json" => {
                if flag == "--json" {
                    headers.push(Pair::new("Content-Type", "application/json"));
                }
                data.push(value());
            }
            "--data-urlencode" => {
                let pair = value();
                let (key, text) = pair.split_once('=').unwrap_or((&pair, ""));
                encoded.push(Pair::new(key, text));
            }
            "-F" | "--form" | "--form-string" => {
                let pair = value();
                let (key, text) = pair.split_once('=').unwrap_or((&pair, ""));
                let mut field = Pair::new(key, text);
                match text.strip_prefix('@').filter(|_| flag != "--form-string") {
                    Some(path) => {
                        field.set("type", "file");
                        field.set("src", path.split(';').next().unwrap_or(path));
                        field.0.remove("value");
                    }
                    None => field.set("type", "text"),
                }
                form.push(field);
            }
            "-u" | "--user" => user = Some(value()),
            "-A" | "--user-agent" => headers.push(Pair::new("User-Agent", &value())),
            "-e" | "--referer" => headers.push(Pair::new("Referer", &value())),
            "-b" | "--cookie" => headers.push(Pair::new("Cookie", &value())),
            "--url" => address = Some(value()),
            "-E" | "--cert" => cert = Some(value()),
            "--key" => cert_key = value(),
            "--cert-type" => cert_type = value(),
            "--pass" => cert_pass = Some(value()),
            "-G" | "--get" => get = true,
            "-I" | "--head" => method = Some("HEAD".into()),
            // Options that take a value this app has no use for.
            "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout" | "-x" | "--proxy" | "--cacert" | "-w" | "--write-out" | "--retry" => {
                value();
            }
            other if other.starts_with('-') => {}
            _ => address = address.or(Some(flag)),
        }
    }
    let mut address = address?;
    if get && !data.is_empty() {
        address.push(if address.contains('?') { '&' } else { '?' });
        address.push_str(&data.join("&"));
        data.clear();
    }
    let has_body = !data.is_empty() || !form.is_empty() || !encoded.is_empty();
    let mut request = Request::new(&method.unwrap_or_else(|| if has_body { "POST".into() } else { "GET".into() }), &address);
    if let Some(cert) = cert {
        // `file:passphrase`, as curl takes it.
        let (path, pass) = cert.split_once(':').unwrap_or((&cert, ""));
        let packed = cert_type.eq_ignore_ascii_case("p12") || [".p12", ".pfx"].iter().any(|end| path.to_lowercase().ends_with(end));
        let certificate = postman_collection::Certificate {
            none: false,
            crt: if packed { String::new() } else { path.to_string() },
            key: cert_key,
            pfx: if packed { path.to_string() } else { String::new() },
            passphrase: cert_pass.unwrap_or_else(|| pass.to_string()),
        };
        postman_collection::Certificate::put(Some(&certificate), &mut request.extra);
    }
    if let Some(user) = user {
        let (name, password) = user.split_once(':').unwrap_or((&user, ""));
        let mut auth = Auth::of("basic");
        auth.set_param("username", name);
        auth.set_param("password", password);
        request.auth = Some(auth);
    }
    let content_type =
        headers.iter().find(|header| header.key().eq_ignore_ascii_case("content-type")).map(|header| header.value().to_lowercase()).unwrap_or_default();
    if !form.is_empty() {
        request.body = Some(Body { mode: Some("formdata".into()), formdata: Some(form), ..Default::default() });
        headers.retain(|header| !header.key().eq_ignore_ascii_case("content-type"));
    } else if !encoded.is_empty() {
        request.body = Some(Body { mode: Some("urlencoded".into()), urlencoded: Some(encoded), ..Default::default() });
    } else if !data.is_empty() {
        let text = data.join("&");
        let mut body = Body { mode: Some("raw".into()), raw: Some(text.clone()), ..Default::default() };
        if content_type.contains("json") || crate::json::looks_like(&text) {
            body.set_language("json");
        } else if content_type.is_empty() || content_type.contains("x-www-form-urlencoded") {
            // What `-d a=1&b=2` sends is a form.
            let rows = postman_collection::url::query_rows(&text).into_iter().map(|(key, value)| Pair::new(&key, &value)).collect();
            body = Body { mode: Some("urlencoded".into()), urlencoded: Some(rows), ..Default::default() };
            headers.retain(|header| !header.key().eq_ignore_ascii_case("content-type"));
        } else {
            body.set_language(if content_type.contains("xml") { "xml" } else { "text" });
        }
        request.body = Some(body);
    }
    request.header = Some(headers);
    Some(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curl_command_is_read_into_a_request() {
        let request = parse(
            "curl -X POST 'https://api.example.com/v1/items?x=1' \\\n  -H 'Authorization: Bearer abc' -H \"Content-Type: application/json\" \\\n  --data-raw '{\"name\": \"it'\\''s\"}'",
        )
        .unwrap();
        assert_eq!((request.method.as_str(), request.url.raw.as_str()), ("POST", "https://api.example.com/v1/items?x=1"));
        assert_eq!(request.header.as_ref().unwrap()[0].value(), "Bearer abc");
        let body = request.body.unwrap();
        assert_eq!((body.raw.as_deref(), body.language().as_str()), (Some("{\"name\": \"it's\"}"), "json"));

        let request = parse("curl https://h/a -d a=1 -d b=2 -u me:secret").unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.body.unwrap().urlencoded.unwrap().len(), 2);
        assert_eq!(request.auth.unwrap().param("password"), "secret");
        let request = parse("curl -G --url http://h/a -d q=1 -F file=@/tmp/a.png;type=image/png -F name=x").unwrap();
        assert_eq!(request.url.raw, "http://h/a?q=1");
        let form = request.body.unwrap().formdata.unwrap();
        assert_eq!((form[0].kind(), form[0].src(), form[1].value()), ("file".into(), "/tmp/a.png".into(), "x".into()));
        assert_eq!(parse("curl -s").map(|r| r.url.raw), None);
        assert!(parse("wget http://h").is_none());
        assert_eq!(words(r#"a $'b\nc' "d \"e\"" f\ g"#), ["a", "b\nc", "d \"e\"", "f g"]);
    }

    #[test]
    fn a_request_is_written_as_curl_and_read_back() {
        let mut request = Request::new("PUT", "{{base}}/v1/:id?x={{x}}");
        request.url.variable.as_mut().unwrap()[0].set("value", "7");
        request.header = Some(vec![Pair::new("X-One", "it's")]);
        let mut body = Body { mode: Some("raw".into()), raw: Some("{\"a\":1}".into()), ..Default::default() };
        body.set_language("json");
        request.body = Some(body);
        let mut scopes = Scopes::default();
        scopes.collection.insert("base".into(), "http://h".into());
        let mut auth = Auth::of("bearer");
        auth.set_param("token", "t");
        let certificate = rest_engine::Certificate { crt: "/c/a.crt".into(), key: "/c/a.key".into(), passphrase: "p".into(), ..Default::default() };
        let command = write(&request, Some(&auth), Some(&certificate), &scopes);
        assert_eq!(
            command,
            "curl -X PUT 'http://h/v1/7?x={{x}}' \\\n  -H 'X-One: it'\\''s' \\\n  -H 'Authorization: Bearer t' \\\n  -H 'Content-Type: application/json' \\\n  --data-raw '{\"a\":1}' \\\n  --cert '/c/a.crt:p' \\\n  --key '/c/a.key'"
        );
        let back = parse(&command).unwrap();
        let read = postman_collection::Certificate::of(&back.extra).unwrap();
        assert_eq!((read.crt.as_str(), read.key.as_str(), read.passphrase.as_str()), ("/c/a.crt", "/c/a.key", "p"));
        assert_eq!((back.method.as_str(), back.url.raw.as_str()), ("PUT", "http://h/v1/7?x={{x}}"));
        assert_eq!(back.header.unwrap().len(), 3);
    }
}
