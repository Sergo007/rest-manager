# Coming from Postman

REST Manager reads and writes Postman's own file formats, so moving over does not convert anything. You can also go back: a collection that went through REST Manager still opens in Postman.

## Import files

Use any of these:

- Press ⌘O and pick the files.
- Drop the files on the window.
- Click the import button in the sidebar and choose **Import Postman files…**.
- Name the files on the command line: `cargo run --release -- file.json`.

You can import these kinds of file, in any mix:

| File | Format |
| --- | --- |
| Collection | Postman Collection v2.1. A v2.0 file is read and written back as v2.1 |
| Environment | `*.postman_environment.json` |
| Globals | `*.postman_globals.json` |

Each imported file is copied into REST Manager's own folder. The file you imported from is not changed.

## Migrate a whole account

This copies every collection and environment of every workspace your Postman account can see.

1. In Postman, open **Settings → API keys** and generate a key.
2. In REST Manager, click the import button in the sidebar and choose **Migrate everything from a Postman account…**. The same command is in the File menu and under ⌘K.
3. Paste the key.

Progress shows in the status bar. Click it to stop; what was already brought over is kept.

Things to know:

- **The key is not stored.** It is used for that run only.
- **Running it again is safe.** What is here already is not fetched twice.
- **Only initial values come over.** Postman's API does not give out the current values of variables, so secrets you kept only as current values have to be typed in again.

## Export back to Postman

Right-click a collection and choose **Export as a Postman collection…**, or right-click an environment and choose **Export as a Postman environment…**.

You can also take the files straight from REST Manager's folder. They are already in Postman's format. See [files](files.md).

## What is kept even though it is not shown

Some things a collection file holds have no screen in REST Manager, such as `protocolProfileBehavior`, item ids, and authorization types that are not supported. They are written back exactly as they were, so nothing is lost on a round trip.

## What Postman does and REST Manager does not yet

**Scripts**

- `require()` of lodash, moment, crypto-js and similar libraries
- `pm.visualizer`
- The collection runner and `setNextRequest`

**Authorization**

- OAuth 2.0 flows. A token the file already holds is sent, but REST Manager cannot fetch a new one.
- Digest, AWS Signature, Hawk, NTLM and OAuth 1. They are kept in the file and not applied.

**Editing and viewing**

- Dragging items in the collections tree
- Search inside a response
- Wrapping long lines. They scroll sideways instead.

**Network**

- Proxies beyond the system's settings
- Your own CA certificates. You can turn TLS verification off in the status bar to reach a server with a self-signed certificate.
- Private keys encrypted in the old PEM style (`Proc-Type: 4,ENCRYPTED`)
- gRPC and WebSocket

**Services**

- Mock servers, monitors and cloud sync. To share collections, [use git](files.md#share-collections-through-git).
