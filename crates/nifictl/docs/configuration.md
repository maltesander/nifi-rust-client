# Configuration

Config file: `~/.nifictl/config.toml` (override with `--config` or `NIFICTL_CONFIG`).

The URL is the scheme, host and port, for example `https://nifi:8443`. URLs with a username or
password are refused. Redirects are not followed, so your password cannot end up on another server.

## Auth types

**Password:**

```toml
[contexts.auth]
type = "password"
username = "admin"
password_env = "NIFI_PASSWORD"     # reads env var at runtime
```

**Token (pre-obtained JWT):**

```toml
[contexts.auth]
type = "token"
token_env = "NIFI_TOKEN"
```

**mTLS:**

```toml
[contexts.auth]
type = "mtls"
client_identity_path = "/path/to/identity.pem"
```

Plaintext `password` and `token` fields are refused by default. Use `password_env` and `token_env`
instead. If you have no other option, set `NIFICTL_ALLOW_PLAINTEXT_SECRETS=1`. `nifictl` then
accepts them and prints a warning.

## Other context fields

| Field | Meaning |
|-------|---------|
| `insecure` | Skip TLS verification (development only). Does not apply to another server, see below. |
| `ca_cert_path` | Extra CA certificate in PEM format |
| `proxied_entities_chain` | Value for the `X-ProxiedEntitiesChain` header |

A context belongs to its `url`. If `--url` or `NIFI_URL` names another server, `insecure`,
`proxied_entities_chain` and the stored password, token or certificate of the context are not used.
Pass credentials for that server, or add a context for it.

## Context management

```bash
nifictl config view               # show config
nifictl config contexts           # list contexts
nifictl config use-context prod   # switch context
nifictl config delete-context old # remove context
```

## Precedence

Flags win over environment variables, which win over the active context, which wins over defaults.
The environment variables are `NIFI_URL`, `NIFI_USERNAME`, `NIFI_PASSWORD` and `NIFI_TOKEN`.
A password you supply with `--password` or `NIFI_PASSWORD` replaces the one from the context.

A context that you name with `--context` beats the environment variables. Variables that you set for
one server are therefore never sent to another. Only if the context has no password of its own is
`NIFI_PASSWORD` used. Flags still win.

> **Note:** `--password` works but is hidden from `--help`, because other local users can read
> command-line flags. Prefer `NIFI_PASSWORD`, the context's `password_env` or the prompt.

## Interactive login

If the context uses password auth and you have not supplied a password, `nifictl` asks for it:

```
$ nifictl login
Password for admin@https://nifi:8443:
Logged in to https://nifi:8443 (token cached)
NiFi version: 2.9.0
```

Without a terminal, for example in CI, it fails instead:

```
error: no password available and stdin is not a TTY
hint: set NIFI_PASSWORD or pass --password
```

The token is cached in a file that only you can read (mode `0600` on Unix). It belongs to one URL
and username, so it is never sent to another server. If NiFi rejects the token and a password is
available, `nifictl` logs in again by itself.

Contexts with token or mTLS auth do not need `login`. It only checks the connection for them.

## Token expiry

`login` prints a warning if the new token expires within one hour:

```
warning: token expires in 42m
```

When the token has expired, commands log in with the password if there is one. Otherwise run
`nifictl login` again.
