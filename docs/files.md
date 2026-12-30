# Files, git and AI assistants

Everything REST Manager knows is in plain files in one folder. There is no database and no server.

## Where the folder is

| System | Folder |
| --- | --- |
| macOS | `~/Library/Application Support/rest-manager/` |
| Linux | `~/.config/rest-manager/` |
| Windows | `%APPDATA%\rest-manager\` |

To open it, press ⌘K and run **Open the folder the collections are kept in**.

To keep the folder somewhere else, set the `REST_MANAGER_HOME` environment variable to the folder you want before you start the app.

## What is in it

```
collections/*.postman_collection.json     one file per collection, Postman Collection v2.1
environments/*.postman_environment.json   one file per environment
globals.postman_globals.json              the global variables
settings.json                             sending options, the theme, certificates by host
history.json                              what was sent
cookies.json                              the cookie jar
```

The collection, environment and globals files are in Postman's own format. Postman can import them as they are.

## Share collections through git

1. Point `REST_MANAGER_HOME` at a folder inside a git repository, or make the folder itself a repository.
2. Add a `.gitignore` for what is personal:

   ```
   cookies.json
   history.json
   settings.json
   ```

3. Commit `collections/`, and the environments that hold no secrets.

Keep secrets out of shared files. Put tokens and passwords in an environment that you do not commit, and refer to them as `{{variables}}` from the collection.

After you pull, the open app picks the changes up by itself.

## Edit the files from outside

You can change the files while the app is open, with an editor, with git, or with an AI assistant.

The app checks the files every second and whenever its window comes to the front, and reads again those that changed:

- **A tab with no unsaved changes** shows what the file has now.
- **A tab with unsaved changes** keeps them and tells you that the file differs.

To read every file again at once, press ⌘R, or click the reload button beside the tree's filter.

## Work with an AI assistant

Because a collection is one JSON file in a documented format, an AI coding assistant can read and edit it for you: add a request, fill in a body from an API's source code, or write a test script.

To tell the assistant what to work on:

1. Right-click a collection, a folder or a request.
2. Choose **Copy path for AI**.
3. Paste into your chat with the assistant, and say what you want changed.

What is copied names the collection's file, the item's place in the tree and where it sits inside the file. The assistant edits the file, and the change appears in the open window.
