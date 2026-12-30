# Getting started

This guide takes you from a fresh checkout to a request that has been sent and saved.

## 1. Build and open the app

You need Rust 1.100 or later. With `rustup` installed, the repository's toolchain file selects the right version.

```bash
git clone https://github.com/Sergo007/rest-manager.git
cd rest-manager
cargo run --release
```

The first build takes a few minutes. After that the app opens in about a second.

Shortcuts in these guides are written for macOS. On Linux and Windows, use Ctrl in place of ⌘.

## 2. Bring in your requests

Choose whichever fits:

- **You have files exported from Postman.** Press ⌘O, or drop the files on the window. Collections, environments and globals are told apart by what they hold, so you can pick them all at once.
- **You have a Postman account.** Click the import button in the sidebar and choose **Migrate everything from a Postman account…**. See [migrate a whole account](postman.md#migrate-a-whole-account).
- **You are starting from nothing.** Press ⌘T for a new request. You can save it to a collection later.

## 3. Send a request

1. Open a request from the sidebar, or press ⌘K and type part of its name.
2. If the request uses `{{variables}}`, choose an environment in the title bar.
3. Press ⌘↵, or click **Send**. While the request is out, the same key cancels it.

The response appears under the request: status, time and size, then the body, headers, test results and what was actually sent.

## 4. Save your changes

Press ⌘S to save the tab to its collection. A request that is not in a collection yet asks which collection to save it into.

Saving writes the collection's JSON file at once. There is no separate sync step.

## 5. Find your way around

| Part of the window | What it is for |
| --- | --- |
| Sidebar (⌘B) | Collections, environments and history. Right-click a row, or click `…`, for its menu |
| Title bar | The search box (⌘K) and the environment in use |
| Tabs | One per open request, collection, folder or environment. ⇧⌘A searches them |
| Console (⌘J) | Every request that went out, those of scripts too, and what scripts logged |
| Status bar | TLS verification, client certificates, redirects, the timeout and the theme |

## Where to go next

- [Requests and responses](requests.md) for everything a request can hold.
- [Variables and environments](variables.md) to stop repeating addresses and tokens.
- [Files, git and AI assistants](files.md) to share collections with your team.
