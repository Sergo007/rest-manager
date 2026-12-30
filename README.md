# rest-manager

A native REST client that works on Postman's own files: what Postman does for collections of requests, in one
desktop window and with no account, no cloud and no Electron. Built the way `gcp-log-explorer` is: drawn with
[GPUI Fast](https://github.com/longbridge/gpui-fast), Zed's look (One Dark / One Light, IBM Plex Sans, Lilex), async
on a tokio runtime beside GPUI's executor (`crates/gpui-tokio`). Scripts run in [Boa](https://boajs.dev), a JavaScript
engine written in Rust.

```bash
cargo run --release                                   # the app
cargo run --release -- ~/Downloads/x.postman_collection.json   # and import these files
cargo test --workspace
```

## The files are Postman's

Collections and environments are kept as the JSON Postman exports, in the config folder
(`~/Library/Application Support/rest-manager/` on macOS; `REST_MANAGER_HOME` puts it elsewhere, in a git repository
for one):

```
collections/*.postman_collection.json     collection v2.1 (v2.0 is read and written back as v2.1)
environments/*.postman_environment.json
globals.postman_globals.json
settings.json  history.json  cookies.json
```

The files may be changed while the app is open, by an editor, by git, or by an AI assistant asked to fill a request
in: the app looks at them every second (and when its window comes to the front) and reads again those that are not
as it left them. A tab nobody edited shows what the file has now; one with changes keeps them and says the file
differs. ⌘R, the ⟳ beside the tree's filter or ⌘K → "Reload the collections and environments from disk" reads every
file again.

What a file holds and the app does not show (saved examples, `protocolProfileBehavior`, ids) is written back as it
was: a collection that went through here still opens in Postman. `cargo run -p postman-collection --example
roundtrip file.json` checks that for a file.

## What it does

- **Import**: the sidebar's button, ⌘O, files dropped on the window, or named on the command line. Collections,
  environments and globals are told apart by what they hold. **Export** from a collection's or environment's menu.
- **Migrate from Postman**: the import button's menu, the File menu or ⌘K → "Migrate everything from a Postman
  account…". Paste an API key (Postman → Settings → API keys); every collection and environment of every workspace
  the key sees is copied, and what is here already is not fetched twice. The key is used for that run and kept
  nowhere. Postman's API gives only the initial values of variables.
- **Collections tree**: folders, requests with their methods; filter by name or address; right-click (or `…`) to add
  a request or folder, rename, duplicate, delete, open the settings.
- **⌘K**: find any request of any collection by name, or run a command.
- **⇧⌘A**, or the ⌄ at the end of the tab bar: the open tabs as a list, narrowed as you type.
- **Request**: method, address with `{{variables}}` and `:path` variables (their values filled in under the field),
  query parameters kept in step with the address, headers, authorization (inherit, none, Bearer, Basic, API key),
  body (raw with a language, form-data with files, x-www-form-urlencoded, binary, GraphQL), description.
  A `curl …` command pasted into the address becomes the request; "Copy as curl" does the reverse.
- **Client certificates** (mutual TLS): the Certificate section of a collection, a folder or a request names a CRT
  file with its KEY file (PEM), or one PFX / PKCS#12 file, and a passphrase if the key is encrypted. The nearest one
  wins: the request's, then its folders', then the collection's; "No client certificate" stops that. Where none is
  named, the certificates by host apply (status bar, or ⌘K → "Client certificates by host…"), as in Postman:
  `api.example.com`, `*.example.com`, `localhost:8443`. Paths may hold `{{variables}}`. A collection's certificate is
  kept in its file under `certificate`, as Postman's schema writes one (Postman's app does not read it); those by
  host are in `settings.json`. `--cert` and `--key` of a pasted curl command are read, and written by "Copy as curl".
- **Scripts**: pre-request and post-response, of the collection, the folders and the request, in Postman's order.
  `pm.sendRequest` (callback or `await`), `pm.variables / environment / collectionVariables / globals`,
  `pm.request` (headers, url, body), `pm.response`, `pm.cookies`, `pm.test`, `pm.expect` (chai's common assertions),
  `pm.execution.skipRequest`, `console.*`, `setTimeout`, `atob`/`btoa`, dynamic variables (`{{$guid}}`,
  `{{$timestamp}}`, `{{$randomInt}}`…), and the legacy `postman.*`, `tests[...]`, `responseBody`.
  What a script sets in the environment, the collection or the globals is written to their files.
- **Cookies**: what servers set is kept (in `cookies.json`, between runs too) and sent back to its domain and path,
  with the requests of scripts as well; a request with a `Cookie` header of its own is sent with that one instead.
  "Cookies" at the end of a request's sections (or ⌘K → "Cookies…") lists them by domain, to add, edit as
  `name=value; Path=/; Expires=…; Secure; HttpOnly` and delete; the number beside it is how many the address is sent
  with. Scripts have `pm.cookies` (`get`, `has`, `toObject`) for the request's address and `pm.cookies.jar()`
  (`set`, `get`, `getAll`, `unset`, `clear`, each with a callback or `await`); there is no allowlist of domains, a
  script reaches every cookie. `cookies.json` holds what signs sessions in: keep it out of git.
- **Response**: status, time, size; the body laid out (JSON keeps every digit and its key order) or raw, headers,
  test results, and what was actually sent. Save the body to a file; save the answer as an example of the request;
  look at the examples a collection came with.
- **Environments**: choose one in the title bar; edit them and the globals as tables.
- **Console** (⌘J): every request sent, those of scripts too, and what scripts logged; optionally with headers and bodies.
- **History** of what was sent; a click opens it as a new request.
- **Status bar**: verify TLS or not, follow redirects or not, a timeout, the theme.

## Keys (Ctrl in place of ⌘ off macOS)

| Key | What |
| --- | --- |
| ⌘↵ | Send (Cancel while it is out) |
| ⌘S | Save the tab to its collection |
| ⌘T, ⌘N / ⌘W / Ctrl+Tab | New request, close tab, next tab |
| ⌘K, ⌘P | Find a request, run a command |
| ⇧⌘A | Search the open tabs |
| ⌘L | Edit the address |
| ⌘B / ⌘J | Sidebar, console |
| ⌘O | Import |
| ⌘R | Reload the collections and environments from disk |
| ⌘/ , Tab, ⇧Tab | In an editor: comment lines, indent, outdent |
| ⌥⌘[ / ⌥⌘] | In an editor: fold the block the caret is in, unfold it (or the arrow beside the line's number) |

## What Postman does and this does not (yet)

- Scripts: `require()` of lodash, moment, crypto-js and the like; `pm.cookies` (the jar is the HTTP client's own);
  `pm.visualizer`; the collection runner and `setNextRequest`.
- Authorization: OAuth 2.0 flows (a token the file holds is sent), Digest, AWS, Hawk, NTLM, OAuth 1 are kept in
  the file and not applied.
- Dragging items in the tree; search inside a response; wrapping long lines (they scroll sideways); proxies beyond
  the system's settings; CA certificates of one's own; keys encrypted the old way (`Proc-Type: 4,ENCRYPTED`); gRPC, WebSocket, mock servers, cloud sync.

## Layout

```
crates/
  gpui-tokio/           a tokio runtime beside GPUI's executor (from gcp-log-explorer)
  postman-collection/   the files: collections, environments, addresses, {{variables}}; no network, no UI
  rest-engine/          sends a request and runs its scripts (reqwest, Boa); src/prelude.js is the pm object
  migrate/              brings a whole account over from another program: Postman's API today, a module a source
rest-manager/           the desktop app
  src/
    app.rs        state, title bar, tabs, console, palette, status bar
    sidebar.rs    the tree, environments, history; import and export
    migration.rs  migrating an account from inside the app
    reload.rs     reading again the files another program changed
    tab.rs        a tab: what is edited, saving it, sending it
    request.rs    a tab's page; response.rs what came back
    code_edit.rs  the editor of many lines (bodies, scripts, responses)
    store.rs      the config folder; curl.rs, json.rs
    widgets.rs, ui.rs, theme.rs, line_edit.rs, scrollbar.rs, selectable.rs   from gcp-log-explorer
```

The crates without UI can be used on their own, from any tokio runtime.
A debug build started with `REST_MANAGER_SEND_ON_START=1` sends the open request at once: a check without the mouse.
