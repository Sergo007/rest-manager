# Scripts

A script is JavaScript that runs before a request is sent or after its response comes back. REST Manager runs scripts written for Postman: the same `pm` object, the same order.

Scripts run in [Boa](https://boajs.dev), a JavaScript engine written in Rust. There is no Node.js and no browser, so Node modules and browser APIs are not available.

## Where scripts go

A request, a folder and a collection each have a **Scripts** section with two scripts:

- **Pre-request** runs before the request is sent. Use it to compute a header, fetch a token or set a variable.
- **Post-response** runs after the response arrives. Use it to test the response or keep a value from it.

## The order they run in

For one request, scripts run from the outside in:

1. The collection's pre-request script
2. Each folder's pre-request script, outermost first
3. The request's pre-request script
4. The request is sent
5. The collection's post-response script
6. Each folder's post-response script, outermost first
7. The request's post-response script

## Examples

Test the response:

```js
pm.test("Status is 200", () => {
  pm.response.to.have.status(200);
});

pm.test("The user has an id", () => {
  pm.expect(pm.response.json().id).to.be.a("number");
});
```

Keep a token for later requests:

```js
pm.environment.set("token", pm.response.json().access_token);
```

Fetch a token before the request goes out:

```js
const response = await pm.sendRequest({
  url: pm.variables.replaceIn("{{baseUrl}}/login"),
  method: "POST",
  header: { "Content-Type": "application/json" },
  body: { mode: "raw", raw: JSON.stringify({ user: "me" }) },
});
pm.request.headers.add("Authorization: Bearer " + response.json().token);
```

Test results appear in the response's **Tests** section. Anything logged with `console.log` appears in the console (⌘J).

## What is available

### Variables

| Object | Scope |
| --- | --- |
| `pm.variables` | This run only. Reads fall through to the other scopes |
| `pm.environment` | The environment in use |
| `pm.collectionVariables` | The collection |
| `pm.globals` | The globals |

What a script sets in the environment, the collection or the globals is written to their files.

### Request and response

| Object | What it gives |
| --- | --- |
| `pm.request` | The headers, URL and body, which a pre-request script can change |
| `pm.response` | The status, headers and body, with `json()` and `text()` |
| `pm.sendRequest` | Sends another request. Takes a callback or can be awaited |
| `pm.execution.skipRequest` | Stops the request from being sent |

### Tests

| Object | What it gives |
| --- | --- |
| `pm.test` | Names a test and runs it |
| `pm.expect` | Chai's common assertions |

### Cookies

| Call | What it does |
| --- | --- |
| `pm.cookies.get`, `has`, `toObject` | Reads the cookies for the request's address |
| `pm.cookies.jar()` | The whole jar: `set`, `get`, `getAll`, `unset`, `clear`, each with a callback or awaited |

There is no allowlist of domains. A script can reach every cookie in the jar.

### Everything else

- `console.log` and the other `console` methods
- `setTimeout`
- `atob` and `btoa`
- Dynamic variables such as `{{$guid}}`, through `pm.variables.replaceIn`
- The legacy API: `postman.*`, `tests[...]` and `responseBody`

## What is not available yet

- `require()` of lodash, moment, crypto-js and similar libraries
- `pm.visualizer`
- The collection runner and `setNextRequest`
