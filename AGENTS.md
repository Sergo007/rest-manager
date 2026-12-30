# AGENTS.md

REST Manager is a native desktop REST client in Rust (GPUI) that works directly on Postman's JSON files.

- `app/`: the desktop app (GPUI Fast)
- `crates/postman-collection/`: Postman collections, environments, `{{variables}}`
- `crates/rest-engine/`: sends requests and runs `pm.*` scripts, no UI
- `crates/migrate/`: imports from a Postman account
- `crates/gpui-tokio/`: tokio beside GPUI's executor

Run: `cargo run`. Check: `cargo test --workspace`, `cargo fmt`. More in [docs/development.md](docs/development.md).
