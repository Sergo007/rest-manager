<h1 align="center">REST Manager</h1>

<p align="center">
  <b>A native REST client that works on Postman's own files.</b><br>
  One desktop window. No account, no cloud, no Electron.
</p>

<p align="center">
  <a href="docs/getting-started.md"><b>Get started</b></a> ·
  <a href="docs/README.md"><b>Docs</b></a> ·
  <a href="docs/postman.md"><b>Coming from Postman</b></a> ·
  <a href="docs/scripts.md"><b>Scripts</b></a> ·
  <a href="docs/shortcuts.md"><b>Shortcuts</b></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/screenshot-dark.png">
    <img src="docs/media/screenshot-light.png" alt="The REST Manager window: collections in the sidebar, a GET request with variables in its address and its query parameters, and the JSON response below with status 200 OK and two passed tests" width="100%">
  </picture>
</p>

<h2 align="center">Why we built it</h2>

Postman, Requestly and most clients like them are built on Electron: each one runs a whole browser to draw its window. With many requests in a workspace they start to freeze, most of all on a machine with 8 GB of memory.

REST Manager is written in Rust on [GPUI](https://www.gpui.rs), the same UI framework the [Zed](https://zed.dev) editor is built on. It draws its window on the GPU with no browser inside, so it answers at once: nothing freezes and there is nothing to wait for. On our machine, with 63 collections and 4,832 requests open, it takes about 250 MB of memory where Postman takes about 1.3 GB.

<h2 align="center">What you get</h2>

- **Your Postman collections, as they are:** collections, environments and globals are kept as the JSON files Postman exports. Import them, or [migrate a whole Postman account](docs/postman.md#migrate-a-whole-account) with an API key. A collection that went through REST Manager still opens in Postman.
- **Requests:** `{{variables}}` and `:path` variables, query parameters, headers, authorization, and raw, form-data, urlencoded, binary and GraphQL bodies. Paste a `curl` command into the address and it becomes the request. See [requests](docs/requests.md).
- **Scripts:** pre-request and post-response scripts with Postman's `pm.*` API, tests and `pm.sendRequest`, run by a JavaScript engine written in Rust. See [scripts](docs/scripts.md).
- **Files you own:** plain JSON in one folder that you can put in git. Edit a file in another program, or ask an AI assistant to fill a request in, and the open window picks the change up. See [files](docs/files.md).
- **Cookies and client certificates:** a cookie jar you can see and edit, and mutual TLS by request, folder, collection or host. See [cookies and certificates](docs/cookies-and-certificates.md).
- **Fast to drive:** ⌘K finds any request of any collection or runs a command, and a console shows every request that went out, those of scripts too.

<h2 align="center">Download it</h2>

The [latest release](https://github.com/Sergo007/rest-manager/releases/latest) has a build for macOS (Apple Silicon and Intel), Linux and Windows. Download the archive for your system and extract it.

**On macOS the first start is blocked.** The app is not notarized by Apple, so macOS says *"REST Manager" can't be opened because Apple cannot check it for malicious software*. Move `REST Manager.app` to Applications, then do one of these, once:

- In Terminal, run:

  ```bash
  xattr -dr com.apple.quarantine "/Applications/REST Manager.app"
  ```

- Or close the warning, open **System Settings → Privacy & Security**, scroll down and click **Open Anyway** next to REST Manager.

After that the app opens like any other.

<h2 align="center">What you need</h2>

- **Rust 1.100 or later**, to build from source. The toolchain file in the repository selects it for you if you use `rustup`.
- **macOS, Linux or Windows.** REST Manager is developed on macOS.

<h2 align="center">Run it</h2>

```bash
git clone https://github.com/Sergo007/rest-manager.git
cd rest-manager
cargo run --release
```

To open the app and import files in one step, name them on the command line:

```bash
cargo run --release -- ~/Downloads/my-api.postman_collection.json
```

The [getting started guide](docs/getting-started.md) takes you from there to your first request.

<h2 align="center">What it does not do yet</h2>

- **Scripts:** `require()` of lodash, moment, crypto-js and the like, `pm.visualizer`, the collection runner and `setNextRequest`.
- **Authorization:** OAuth 2.0 flows, Digest, AWS, Hawk, NTLM and OAuth 1 are kept in the file and not applied. A token the file already holds is sent.
- **Other:** dragging items in the tree, search inside a response, wrapping long lines, proxies beyond the system's settings, your own CA certificates, gRPC, WebSocket, mock servers and cloud sync.

The full list is in [coming from Postman](docs/postman.md#what-postman-does-and-rest-manager-does-not-yet).

<p align="center">
  <a href="docs/development.md"><b>Build guide</b></a> ·
  <a href="docs/development.md#layout"><b>Developer docs</b></a> ·
  <a href="https://github.com/Sergo007/rest-manager/issues"><b>Issues</b></a>
</p>

<sub>REST Manager is released under the [GNU LGPL, version 3](LICENSE). Dependencies keep their own licences. The bundled fonts, IBM Plex Sans and Lilex, are under the SIL Open Font License, see [their notices](app/assets/fonts).</sub>

<sub>NOT AN OFFICIAL POSTMAN PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH POSTMAN, INC. Postman is a trademark of Postman, Inc.</sub>
