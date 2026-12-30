# Cookies and client certificates

## Cookies

REST Manager keeps the cookies that servers set and sends them back to the same domain and path, as a browser does. This also applies to requests sent by scripts. Cookies are kept between runs of the app.

A request that has a `Cookie` header of its own is sent with that header instead of the jar's cookies.

### See and edit cookies

Click **Cookies** at the end of a request's sections, or press ⌘K and run **Cookies…**. The number beside the button is how many cookies the current address is sent with.

Cookies are listed by domain. You can:

- **Add** a cookie: type a domain, such as `api.example.com`, and add a cookie to it.
- **Edit** a cookie as text, in the form `name=value; Path=/; Expires=…; Secure; HttpOnly`.
- **Delete** one cookie, or run **Forget every cookie** from ⌘K.

Scripts can read and change cookies too. See [scripts](scripts.md#cookies).

### Keep cookies out of git

Cookies are stored in `cookies.json` in [REST Manager's folder](files.md). That file holds what signs your sessions in. If you keep the folder in git, add `cookies.json` to `.gitignore`.

## Client certificates

A client certificate proves who you are to a server that asks for one. This is called mutual TLS, or mTLS.

### Name a certificate

You can name a certificate in two ways.

**On a request, a folder or a collection.** Open its **Certificate** section and choose **Certificate files**. Give either:

- A CRT file with its KEY file, both in PEM format, or
- One PFX (PKCS#12) file

Add the passphrase if the key or the PFX file is encrypted.

**By host.** Click the certificates item in the status bar, or press ⌘K and run **Client certificates by host…**. Add a host and its certificate files, then press ⌘S. A host is written the way Postman writes one:

| Host | Matches |
| --- | --- |
| `api.example.com` | That host |
| `*.example.com` | Every subdomain |
| `localhost:8443` | That host on that port |

### Which certificate is used

The nearest one wins:

1. The request's own certificate
2. Its folders', innermost first
3. The collection's
4. The certificate for the host

Choose **No client certificate** in a Certificate section to send without one, whatever the parent or the host's entry says. The section shows which certificate is in effect.

A request's certificate is also used for what its scripts send with `pm.sendRequest`.

### Share a collection that uses a certificate

A certificate path can hold `{{variables}}`. A shared collection can name `{{certs}}/client.crt`, and each person sets `certs` in their own environment to where the files are on their machine.

### Where certificates are stored

| Certificate | Stored in |
| --- | --- |
| A collection's, a folder's or a request's | The collection's file, under `certificate`. Postman's app does not read it |
| By host | `settings.json`, on this machine only |

Only the paths are stored. The certificate files stay where they are.
