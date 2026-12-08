//! A request's address: split into the parts a collection stores beside `raw` (protocol, host,
//! path, query), and joined again when the query's table is edited.

use crate::{Pair, Url};

/// `raw` up to its query, the query, and the fragment.
fn cut(raw: &str) -> (&str, Option<&str>, Option<&str>) {
    let (rest, hash) = match raw.split_once('#') {
        Some((rest, hash)) => (rest, Some(hash)),
        None => (raw, None),
    };
    match rest.split_once('?') {
        Some((base, query)) => (base, Some(query), hash),
        None => (rest, None, hash),
    }
}

/// The rows of a query string: `a=1&b` is `a: 1`, `b: (nothing)`. Nothing is decoded: the table
/// shows what the address says.
pub fn query_rows(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            (key.to_string(), value.to_string())
        })
        .collect()
}

/// The query of an address as typed.
pub fn query_of(raw: &str) -> Vec<(String, String)> {
    cut(raw).1.map(query_rows).unwrap_or_default()
}

/// The address with this query in place of its own.
pub fn with_query(raw: &str, rows: &[(String, String)]) -> String {
    let (base, _, hash) = cut(raw);
    let mut out = base.to_string();
    for (index, (key, value)) in rows.iter().enumerate() {
        out.push(if index == 0 { '?' } else { '&' });
        out.push_str(key);
        if !value.is_empty() {
            out.push('=');
            out.push_str(value);
        }
    }
    if let Some(hash) = hash {
        out.push('#');
        out.push_str(hash);
    }
    out
}

/// The path's variables: the segments written `:name`, once each, in their order.
pub fn path_variables(raw: &str) -> Vec<String> {
    let (base, _, _) = cut(raw);
    let path = match base.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, path)| path),
        None => base.split_once('/').map_or("", |(_, path)| path),
    };
    let mut names: Vec<String> = Vec::new();
    for segment in path.split('/') {
        if let Some(name) = segment.strip_prefix(':').filter(|name| !name.is_empty()) {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// The address with its `:name` segments replaced by what `value` gives for them.
pub fn with_path_variables(raw: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let (base, query, hash) = cut(raw);
    let (head, path) = match base.split_once("://") {
        Some((scheme, rest)) => match rest.split_once('/') {
            Some((host, path)) => (format!("{scheme}://{host}"), Some(path)),
            None => (base.to_string(), None),
        },
        None => match base.split_once('/') {
            Some((host, path)) => (host.to_string(), Some(path)),
            None => (base.to_string(), None),
        },
    };
    let mut out = head;
    if let Some(path) = path {
        for segment in path.split('/') {
            out.push('/');
            match segment.strip_prefix(':').filter(|name| !name.is_empty()).and_then(&value) {
                Some(value) => out.push_str(&value),
                None => out.push_str(segment),
            }
        }
    }
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    if let Some(hash) = hash {
        out.push('#');
        out.push_str(hash);
    }
    out
}

impl Url {
    /// Splits an address as typed. Rows that are not sent are not in it: [`Url::update`] keeps them.
    pub fn parse(raw: &str) -> Url {
        let mut url = Url::default();
        url.update(raw);
        url
    }

    /// Takes a new address: the parts are split again, the query's rows and the path's variables
    /// keep what they had beside key and value (a description, being disabled).
    pub fn update(&mut self, raw: &str) {
        let raw = raw.trim();
        let (base, query, hash) = cut(raw);
        let (protocol, rest) = match base.split_once("://") {
            Some((protocol, rest)) => (Some(protocol.to_string()), rest),
            None => (None, base),
        };
        let (authority, path) = match rest.split_once('/') {
            Some((authority, path)) => (authority, Some(path)),
            None => (rest, None),
        };
        // A port is digits or a variable after the last colon; `{{a:b}}` is not one.
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && !port.contains('}') || port.starts_with("{{") => {
                (host, Some(port.to_string()))
            }
            _ => (authority, None),
        };
        self.raw = raw.to_string();
        self.protocol = protocol;
        self.host = (!host.is_empty()).then(|| {
            // A variable is one part whatever dots it has in it.
            if host.contains("{{") { vec![host.to_string()] } else { host.split('.').map(str::to_string).collect() }
        });
        self.port = port;
        self.path = path.map(|path| path.split('/').map(str::to_string).collect());
        self.hash = hash.map(str::to_string);

        let old = self.query.take().unwrap_or_default();
        let mut rows: Vec<Pair> = Vec::new();
        let mut used = vec![false; old.len()];
        for (key, value) in query.map(query_rows).unwrap_or_default() {
            let found = old.iter().enumerate().position(|(index, pair)| !used[index] && !pair.disabled() && pair.key() == key);
            let mut pair = match found {
                Some(index) => {
                    used[index] = true;
                    old[index].clone()
                }
                None => Pair::new(&key, ""),
            };
            pair.set("value", &value);
            rows.push(pair);
        }
        // The rows that are not sent stay in the table.
        rows.extend(old.into_iter().filter(Pair::disabled));
        self.query = (query.is_some() || !rows.is_empty()).then_some(rows);

        let old = self.variable.take().unwrap_or_default();
        let names = path_variables(raw);
        let variables: Vec<Pair> = names
            .iter()
            .map(|name| old.iter().find(|pair| pair.key() == *name).cloned().unwrap_or_else(|| Pair::new(name, "")))
            .collect();
        self.variable = (!variables.is_empty()).then_some(variables);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_split_as_postman_splits_it() {
        let url = Url::parse("{{baseUrl}}/v1/:practiceid/encounter/:encounterid?a=1&b&c=x=y#top");
        assert_eq!(url.protocol, None);
        assert_eq!(url.host.as_deref(), Some(&["{{baseUrl}}".to_string()][..]));
        assert_eq!(url.path.as_ref().unwrap(), &["v1", ":practiceid", "encounter", ":encounterid"]);
        let query: Vec<_> = url.query.as_ref().unwrap().iter().map(|p| (p.key(), p.value())).collect();
        assert_eq!(query, [("a".into(), "1".into()), ("b".into(), "".into()), ("c".into(), "x=y".into())]);
        assert_eq!(url.variable.as_ref().unwrap().iter().map(Pair::key).collect::<Vec<_>>(), ["practiceid", "encounterid"]);
        assert_eq!(url.hash.as_deref(), Some("top"));

        let url = Url::parse("https://pcc.eventus.cybx.io:8443/pcc-events");
        assert_eq!((url.protocol.as_deref(), url.port.as_deref()), (Some("https"), Some("8443")));
        assert_eq!(url.host.as_ref().unwrap(), &["pcc", "eventus", "cybx", "io"]);
        assert_eq!(url.query, None);
        let url = Url::parse("http://localhost:{{port}}/a");
        assert_eq!(url.port.as_deref(), Some("{{port}}"));
        let url = Url::parse("localhost:9090");
        assert_eq!((url.host.as_ref().unwrap().len(), url.port.as_deref(), url.path), (1, Some("9090"), None));
    }

    #[test]
    fn an_edited_address_keeps_what_its_rows_had() {
        let mut url = Url::parse("http://a/:id/:other?x=1&y=2");
        url.query.as_mut().unwrap()[0].set_description("the x");
        url.variable.as_mut().unwrap()[0].set("value", "7");
        let mut off = Pair::new("z", "3");
        off.set_disabled(true);
        url.query.as_mut().unwrap().push(off);
        url.update("http://a/:id?y=5&x=4&w=0");
        let query = url.query.as_ref().unwrap();
        assert_eq!(query.iter().map(|p| (p.key(), p.value())).collect::<Vec<_>>(), [
            ("y".to_string(), "5".to_string()),
            ("x".into(), "4".into()),
            ("w".into(), "0".into()),
            ("z".into(), "3".into())
        ]);
        assert_eq!(query[1].description(), "the x");
        assert!(query[3].disabled());
        let variables = url.variable.as_ref().unwrap();
        assert_eq!((variables.len(), variables[0].value()), (1, "7".to_string()));
    }

    #[test]
    fn the_query_and_the_path_variables_are_put_in() {
        let rows = [("a".to_string(), "1".to_string()), ("b".to_string(), String::new())];
        assert_eq!(with_query("http://a/b?old=1#h", &rows), "http://a/b?a=1&b#h");
        assert_eq!(with_query("{{u}}/b", &[]), "{{u}}/b");
        assert_eq!(query_of("x?a=1&&b=2"), [("a".into(), "1".into()), ("b".into(), "2".into())]);
        let filled = with_path_variables("{{u}}/v1/:id/x/:none?q=:id", |name| (name == "id").then(|| "42".to_string()));
        assert_eq!(filled, "{{u}}/v1/42/x/:none?q=:id");
        assert_eq!(with_path_variables("http://h:80/:a", |_| Some("b".into())), "http://h:80/b");
        assert_eq!(path_variables("http://h:80"), Vec::<String>::new());
    }
}
