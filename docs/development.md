# Development

## Build and test

```bash
cargo run --release                                            # the app
cargo run --release -- ~/Downloads/x.postman_collection.json   # and import these files
cargo test --workspace
```

Rust 1.100 is required. `rust-toolchain.toml` selects it, with `rustfmt` and `clippy`.

In debug builds, the UI's dependencies are still compiled with optimizations. GPUI lays out and paints every frame, and an unoptimized build of it does not behave like the app people run.

## How it is built

- **UI:** [GPUI Fast](https://github.com/longbridge/gpui-fast), Zed's GPUI with retained views and cached scroll layers. The look is Zed's: One Dark and One Light, IBM Plex Sans and Lilex.
- **Async:** a tokio runtime beside GPUI's own executor, in `crates/gpui-tokio`.
- **HTTP:** reqwest with rustls.
- **Scripts:** [Boa](https://boajs.dev), a JavaScript engine written in Rust. The `pm` object is `crates/rest-engine/src/prelude.js`.

## Layout

```
crates/
  gpui-tokio/           a tokio runtime beside GPUI's executor
  postman-collection/   the files: collections, environments, addresses, {{variables}}; no network, no UI
  rest-engine/          sends a request and runs its scripts (reqwest, Boa)
  migrate/              brings a whole account over from another program: Postman's API today, one module per source
app/                    the desktop app
  src/
    app.rs        state, title bar, tabs, console, palette, status bar
    sidebar.rs    the tree, environments, history; import and export
    migration.rs  migrating an account from inside the app
    reload.rs     reading again the files another program changed
    tab.rs        a tab: what is edited, saving it, sending it
    request.rs    a tab's page
    response.rs   what came back
    cookies.rs    the cookie jar's page
    code_edit.rs  the editor of many lines (bodies, scripts, responses)
    store.rs      the config folder
    curl.rs       reading and writing curl commands
    json.rs       laying JSON out
    widgets.rs, ui.rs, theme.rs, line_edit.rs, scrollbar.rs, selectable.rs   shared UI parts
```

The crates without UI can be used on their own, from any tokio runtime.

## Checking a round trip

A collection must come out of REST Manager as Postman can still read it, including the parts the app does not show. To check that for a file:

```bash
cargo run -p postman-collection --example roundtrip file.json
```

## Debug switches

These environment variables work in debug builds only:

| Variable | What it does |
| --- | --- |
| `REST_MANAGER_SEND_ON_START=1` | Sends the open request at once: a check without the mouse |
| `REST_MANAGER_TABS_ON_START=1` | Opens the tab list on start |
| `REST_MANAGER_COOKIES_ON_START=1` | Opens the cookies page on start |
| `REST_MANAGER_MIGRATE_ON_START=<key>` | Starts a Postman migration with this API key |
| `REST_MANAGER_POSTMAN_API=<url>` | Uses another address for Postman's API, for tests |

`REST_MANAGER_HOME` works in every build. It sets the folder the files are kept in.
