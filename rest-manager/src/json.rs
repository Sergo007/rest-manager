//! JSON as text: told from other text, and laid out over lines without being parsed into values,
//! so that a number keeps every digit it came with and keys keep their order.

/// Whether a body is text: UTF-8, without the control bytes a binary file has.
pub fn is_text(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    if head.iter().any(|byte| *byte == 0) {
        return false;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        // A cut in the middle of a character is still text; bytes that are no characters are not.
        Err(error) => error.valid_up_to() > 0 && bytes.len() - error.valid_up_to() < 4,
    }
}

/// Whether a text starts as JSON does: with an object or an array.
pub fn looks_like(text: &str) -> bool {
    matches!(text.trim_start().trim_start_matches('\u{feff}').as_bytes().first(), Some(b'{' | b'['))
}

/// The text indented, two spaces a level; `None` when it is not JSON.
pub fn pretty(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('\u{feff}');
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(inner) = chars.next() {
                    out.push(inner);
                    match inner {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(|next| next.is_whitespace()) {
                    chars.next();
                }
                // An empty object or array stays on its line.
                match chars.peek() {
                    Some('}' | ']') => out.extend(chars.next()),
                    _ => {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_laid_out_as_it_is_written() {
        let text = r#"{"a":[1,2.50,{"b":"x, {y}: \"z\""}],"big":12345678901234567890123,"e":{},"l":[ ]}"#;
        let expected = "{\n  \"a\": [\n    1,\n    2.50,\n    {\n      \"b\": \"x, {y}: \\\"z\\\"\"\n    }\n  ],\n  \"big\": 12345678901234567890123,\n  \"e\": {},\n  \"l\": []\n}";
        assert_eq!(pretty(text).as_deref(), Some(expected));
        assert_eq!(pretty(expected).as_deref(), Some(expected));
        assert_eq!(pretty("{\"a\": }"), None);
        assert_eq!(pretty("plain"), None);
        assert!(looks_like(" [1]") && !looks_like("<html>"));
    }

    #[test]
    fn text_is_told_from_bytes() {
        assert!(is_text("привіт {}".as_bytes()));
        assert!(is_text(b""));
        assert!(!is_text(&[0x89, b'P', b'N', b'G', 0, 1]));
        assert!(!is_text(&[0xff, 0xfe, 0xfd, 0xfc, 0xfb]));
    }
}
