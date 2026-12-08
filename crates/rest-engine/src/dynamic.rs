//! Postman's dynamic variables: `{{$guid}}`, `{{$timestamp}}`, `{{$randomInt}}` and some of the
//! `$random…` family. A new value every time one is filled in.

use std::cell::Cell;
use std::hash::{BuildHasher, Hasher};

thread_local! {
    static STATE: Cell<u64> = const { Cell::new(0) };
}

/// A random number: xorshift, seeded from the standard library's hasher keys.
pub fn random() -> u64 {
    STATE.with(|state| {
        let mut x = state.get();
        if x == 0 {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos()));
            x = hasher.finish() | 1;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        state.set(x);
        x
    })
}

fn pick(list: &[&'static str]) -> &'static str {
    list[(random() % list.len() as u64) as usize]
}

pub fn uuid() -> String {
    let (a, b) = (random(), random());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        ((b >> 48) & 0x3fff) | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

const FIRST: &[&str] = &["Ada", "Grace", "Linus", "Margaret", "Dennis", "Barbara", "Ken", "Radia", "Alan", "Olena", "Taras", "Iryna"];
const LAST: &[&str] = &["Lovelace", "Hopper", "Ritchie", "Hamilton", "Liskov", "Thompson", "Perlman", "Turing", "Shevchenko", "Kovalenko"];
const WORDS: &[&str] = &["alpha", "bravo", "cedar", "delta", "ember", "fjord", "grove", "harbor", "island", "juniper", "kestrel", "lagoon"];

/// The value of a dynamic variable, `$` included in its name; `None` when it is not one.
pub fn value(name: &str) -> Option<String> {
    let name = name.trim().strip_prefix('$')?;
    let now = chrono::Utc::now();
    Some(match name {
        "guid" | "randomUUID" => uuid(),
        "timestamp" => now.timestamp().to_string(),
        "isoTimestamp" => now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "randomInt" => (random() % 1001).to_string(),
        "randomBoolean" => (random() % 2 == 0).to_string(),
        "randomAlphaNumeric" => {
            let set = b"abcdefghijklmnopqrstuvwxyz0123456789";
            (set[(random() % set.len() as u64) as usize] as char).to_string()
        }
        "randomHexColor" | "randomColor" => format!("#{:06x}", random() & 0xff_ffff),
        "randomFirstName" => pick(FIRST).to_string(),
        "randomLastName" => pick(LAST).to_string(),
        "randomFullName" => format!("{} {}", pick(FIRST), pick(LAST)),
        "randomUserName" => format!("{}.{}{}", pick(FIRST).to_lowercase(), pick(LAST).to_lowercase(), random() % 100),
        "randomEmail" | "randomExampleEmail" => {
            format!("{}.{}{}@example.com", pick(FIRST).to_lowercase(), pick(LAST).to_lowercase(), random() % 100)
        }
        "randomWord" | "randomNoun" | "randomLoremWord" => pick(WORDS).to_string(),
        "randomWords" | "randomLoremWords" => format!("{} {} {}", pick(WORDS), pick(WORDS), pick(WORDS)),
        "randomIP" => format!("{}.{}.{}.{}", random() % 256, random() % 256, random() % 256, random() % 256),
        "randomPassword" => format!("{:015x}", random() & 0x0fff_ffff_ffff_ffff),
        "randomDateRecent" | "randomDatePast" => {
            (now - chrono::Duration::seconds((random() % 86_400) as i64)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        }
        "randomDateFuture" => {
            (now + chrono::Duration::seconds((random() % 31_536_000) as i64)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_variables_have_their_shapes() {
        let id = value("$guid").unwrap();
        assert_eq!((id.len(), id.as_bytes()[14], id.matches('-').count()), (36, b'4', 4));
        assert_ne!(value("$randomUUID"), value("$randomUUID"));
        assert!(value("$timestamp").unwrap().parse::<i64>().unwrap() > 1_700_000_000);
        assert!(value("$randomInt").unwrap().parse::<u32>().unwrap() <= 1000);
        assert!(value("$isoTimestamp").unwrap().ends_with('Z'));
        assert_eq!(value("guid"), None);
        assert_eq!(value("$nothing"), None);
    }
}
