# Variables and environments

A variable lets you write a value once and use it in many requests. Write it as `{{name}}` in an address, a header, a body, an authorization field, a certificate path, or the value of another variable.

## Where variables live

| Scope | Where to edit it | Use it for |
| --- | --- | --- |
| Environment | The sidebar's **Environments** view, or the pencil in the title bar | Values that differ by server: base addresses, tokens, accounts |
| Collection | The collection's settings, **Variables** section | Values that belong to one API |
| Globals | ⌘K → **Edit the global variables** | Values every request should see |

## Which value wins

When the same name is defined in more than one place, the value is looked for in this order:

1. The environment in use
2. The collection
3. The globals

A value a script sets with `pm.variables.set` wins over all three while that request runs.

## Use an environment

Choose the environment in the title bar. Only one is in use at a time, and **No environment** is a valid choice.

In the **Environments** view you can create, import, duplicate, export and delete environments. Right-click one for its menu.

## Dynamic variables

Names that start with `$` produce a new value each time they are used, as in Postman:

| Variable | Value |
| --- | --- |
| `{{$guid}}`, `{{$randomUUID}}` | A random UUID |
| `{{$timestamp}}` | The current time in seconds |
| `{{$isoTimestamp}}` | The current time as an ISO 8601 date |
| `{{$randomInt}}` | A whole number from 0 to 1000 |
| `{{$randomBoolean}}` | `true` or `false` |
| `{{$randomAlphaNumeric}}` | One letter or digit |
| `{{$randomHexColor}}`, `{{$randomColor}}` | A colour such as `#1a2b3c` |
| `{{$randomFirstName}}`, `{{$randomLastName}}`, `{{$randomFullName}}` | A name |
| `{{$randomUserName}}`, `{{$randomPassword}}` | A user name, a password |
| `{{$randomEmail}}`, `{{$randomExampleEmail}}` | An email address |
| `{{$randomWord}}`, `{{$randomNoun}}`, `{{$randomLoremWord}}` | One word |
| `{{$randomWords}}`, `{{$randomLoremWords}}` | Three words |
| `{{$randomIP}}` | An IPv4 address |
| `{{$randomDateRecent}}`, `{{$randomDatePast}}`, `{{$randomDateFuture}}` | A date |

Postman's other dynamic variables are not filled in.

## Variables set by scripts

A script can set a value in the environment, the collection or the globals. The value is written to that scope's file, so it is still there next time. See [scripts](scripts.md#variables).

If a script sets an environment variable while no environment is chosen, the value is not kept, and the console says so.
