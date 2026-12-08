//! Reads a collection and writes it back: `cargo run -p postman-collection --example roundtrip file.json`.
//! Says whether what was written is the JSON that was read, and prints nothing of the content.

use postman_collection::Collection;
use serde_json::Value;

fn differences(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    if out.len() >= 20 {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for key in x.keys().chain(y.keys().filter(|key| !x.contains_key(*key))) {
                match (x.get(key), y.get(key)) {
                    (Some(p), Some(q)) => differences(&format!("{path}/{key}"), p, q, out),
                    (Some(_), None) => out.push(format!("{path}/{key}: lost")),
                    _ => out.push(format!("{path}/{key}: added")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            x.iter().zip(y).enumerate().for_each(|(index, (p, q))| differences(&format!("{path}/{index}"), p, q, out));
        }
        _ if a != b => out.push(format!("{path}: differs")),
        _ => {}
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let text = std::fs::read_to_string(&path).expect("readable");
    let started = std::time::Instant::now();
    let collection = Collection::from_json(&text).expect("a collection");
    let read = started.elapsed();
    let written = collection.to_json();
    println!("{} requests, read in {read:?}, written in {:?}", collection.requests().len(), started.elapsed() - read);
    let (a, b): (Value, Value) = (serde_json::from_str(&text).unwrap(), serde_json::from_str(&written).unwrap());
    let mut out = Vec::new();
    differences("", &a, &b, &mut out);
    if out.is_empty() {
        println!("written back as it was read ({} bytes, {} read)", written.len(), text.len());
    } else {
        out.iter().for_each(|line| println!("{line}"));
        std::process::exit(1);
    }
}
