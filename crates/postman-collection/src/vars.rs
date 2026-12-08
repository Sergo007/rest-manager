//! `{{variables}}`: finding them in a text and filling them in.

use std::collections::BTreeMap;

/// The values of one scope, by name.
pub type Vars = BTreeMap<String, String>;

/// The scopes a request sees, the later over the earlier: globals, the collection's variables,
/// the environment, and what a script set for this run only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scopes {
    pub globals: Vars,
    pub collection: Vars,
    pub environment: Vars,
    pub local: Vars,
}

impl Scopes {
    pub fn get(&self, name: &str) -> Option<&str> {
        [&self.local, &self.environment, &self.collection, &self.globals]
            .into_iter()
            .find_map(|scope| scope.get(name))
            .map(String::as_str)
    }

    /// The name of the scope a variable comes from, for a tooltip.
    pub fn source(&self, name: &str) -> Option<&'static str> {
        [(&self.local, "local"), (&self.environment, "environment"), (&self.collection, "collection"), (&self.globals, "globals")]
            .into_iter()
            .find_map(|(scope, label)| scope.contains_key(name).then_some(label))
    }

    /// Fills the variables in; one that is not set stays as it is written.
    pub fn fill(&self, text: &str) -> String {
        fill(text, &|name| self.get(name).map(str::to_string))
    }
}

/// The byte ranges of the `{{name}}` in a text, braces included, with the names.
pub fn find(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find("{{").map(|at| from + at) {
        let Some(close) = text[open + 2..].find("}}").map(|at| open + 2 + at) else { break };
        // `{{{{a}}`: the variable starts at the last `{{` before its end.
        let open = text[open..close].rfind("{{").map_or(open, |at| open + at);
        let name = &text[open + 2..close];
        if !name.is_empty() && !name.contains('\n') {
            out.push((open..close + 2, name));
        }
        from = close + 2;
    }
    out
}

/// How deep a value that names another variable is followed.
const DEPTH: usize = 8;

/// Fills in every `{{name}}` that `lookup` knows. A value may name other variables.
pub fn fill(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    fn pass(text: &str, lookup: &dyn Fn(&str) -> Option<String>, depth: usize) -> String {
        let found = find(text);
        if found.is_empty() {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (range, name) in found {
            out.push_str(&text[at..range.start]);
            match lookup(name.trim()) {
                Some(value) if depth < DEPTH => out.push_str(&pass(&value, lookup, depth + 1)),
                Some(value) => out.push_str(&value),
                None => out.push_str(&text[range.clone()]),
            }
            at = range.end;
        }
        out.push_str(&text[at..]);
        out
    }
    pass(text, lookup, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_are_found_and_filled_in() {
        let mut scopes = Scopes::default();
        scopes.globals.insert("host".into(), "global.example".into());
        scopes.collection.insert("host".into(), "example.com".into());
        scopes.collection.insert("baseUrl".into(), "https://{{host}}/api".into());
        scopes.environment.insert("id".into(), "7".into());
        scopes.local.insert("id".into(), "8".into());
        assert_eq!(scopes.fill("{{baseUrl}}/v1/{{id}}/{{ id }}/{{missing}}"), "https://example.com/api/v1/8/8/{{missing}}");
        assert_eq!(scopes.source("host"), Some("collection"));
        assert_eq!(scopes.source("none"), None);
        let text = "a {{x}} {{ {{y}} }} {{";
        assert_eq!(find(text).iter().map(|(_, name)| *name).collect::<Vec<_>>(), ["x", "y"]);
        assert_eq!(fill("{{}} {{a}}", &|_| Some("1".into())), "{{}} 1");
    }

    #[test]
    fn a_variable_that_names_itself_ends() {
        let mut scopes = Scopes::default();
        scopes.local.insert("a".into(), "{{a}}!".into());
        assert!(scopes.fill("{{a}}").starts_with("{{a}}!"));
    }
}
