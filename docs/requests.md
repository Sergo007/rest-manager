# Requests and responses

## Collections, folders and requests

The sidebar's **Collections** view shows every collection as a tree of folders and requests.

- **Filter** the tree with the field at the top. It matches names and addresses. The button beside it switches to matching collection names only.
- **Right-click** a row, or click `…`, to add a request or folder, rename, duplicate, delete, or open the settings.
- **Collection and folder settings** hold what their requests share: authorization, scripts, a client certificate and, for a collection, variables.

Press ⌘T for a new request that belongs to no collection. ⌘S asks which collection to save it into.

## The address

Type the method and the address. The address can hold:

- **`{{variables}}`**, filled in from the environment, the collection and the globals. See [variables](variables.md).
- **`:path` variables**, such as `/users/:id`. Their values are filled in under the address, in the Params section.
- **Query parameters.** The table in the Params section and the address are kept in step: edit either one.

Press ⌘L to jump to the address from anywhere.

## Paste a curl command

Paste a `curl …` command into the address and it becomes the request: method, address, headers, body, and `--cert` and `--key` if it has them.

To go the other way, click the terminal icon beside the request, or press ⌘K and run **Copy the request as curl**.

## Headers

Add headers in the Headers section. These are added for you when you do not set them:

- `User-Agent` and `Accept`
- `Content-Type`, from the body
- `Authorization`, from the Authorization section

A header you set yourself always wins.

## Authorization

| Type | What is sent |
| --- | --- |
| Inherit from the parent | Whatever the nearest folder or the collection says. The section shows which one is in effect |
| No authorization | Nothing is added |
| Bearer token | `Authorization: Bearer <token>` |
| Basic | `Authorization: Basic <base64 of username:password>` |
| API key | A header or a query parameter with the name and value you give |

Every field takes `{{variables}}`, so a token can live in an environment and not in the collection.

Other types that a Postman file may hold are kept in the file but not applied. See [what is not supported yet](postman.md#what-postman-does-and-rest-manager-does-not-yet).

## Body

| Kind | Notes |
| --- | --- |
| Raw | JSON, text, XML, HTML or JavaScript. For JSON, a button lays the body out over lines |
| Form-data | Each row is a text field or a file to upload |
| x-www-form-urlencoded | A table of names and values |
| Binary | A file's bytes are the body. `Content-Type` is `application/octet-stream` unless a header sets it |
| GraphQL | A query and its variables as JSON |

## The editor

Bodies and scripts are edited in the same editor.

| Key | What it does |
| --- | --- |
| ⌘/ | Comment or uncomment the lines |
| Tab, ⇧Tab | Indent, outdent |
| ⌥⌘[ | Fold the block the caret is in |
| ⌥⌘] | Unfold it |

You can also fold a block with the arrow beside its line number. Matching brackets are highlighted.

## The response

After you send a request, the response shows:

- **Status, time and size.**
- **Body**, laid out (tick **Pretty**) or raw. JSON keeps every digit of its numbers and the order of its keys. You can copy the body or save it to a file. A body that is not text is offered as a file to save.
- **Headers.**
- **Tests**, the results of `pm.test` calls in your scripts.
- **What was sent**: the request as it went out, after the scripts ran and with the variables filled in.

### Examples

Click the save icon on a response to keep it as an example of the request. The **Examples** button lists the answers saved with a request, including those a collection came with from Postman.

## The console

Press ⌘J to open the console. It lists every request that went out, including those sent by scripts with `pm.sendRequest`, and everything scripts logged with `console.log`. Tick **Headers and bodies** to see the full exchange.

## History

The sidebar's **History** view lists what you sent. Click an entry to open it as a new request.

## Sending options

These are in the status bar and apply to every request:

| Option | What it does |
| --- | --- |
| TLS verified / not verified | Turn verification off to reach a server with a self-signed certificate |
| Client certificates | Certificates by host. See [client certificates](cookies-and-certificates.md#client-certificates) |
| Follows redirects / Redirects shown | Follow a 3xx answer to where it points, or show the 3xx answer itself |
| Timeout | How long a request may take, up to 3600 seconds. 0 means no timeout |
