# nifictl

[![CI](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml/badge.svg)](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/nifictl.svg)](https://crates.io/crates/nifictl)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](https://github.com/maltesander/nifi-rust-client/blob/main/LICENSE)
![MSRV: 1.88](https://img.shields.io/badge/MSRV-1.88-blue.svg)

CLI tool for [Apache NiFi](https://nifi.apache.org) 2.x, built on
[nifi-rust-client](../nifi-rust-client/).

Almost every NiFi REST endpoint is available as a subcommand. File uploads are the
exception. On top of that there are shortcut commands for common tasks.

## Installation

```bash
cargo install nifictl
```

## Quick start

```bash
# Configure a context
mkdir -p ~/.nifictl
cat > ~/.nifictl/config.toml <<'EOF'
current_context = "local"

[[contexts]]
name = "local"
url = "https://localhost:8443"
insecure = true

[contexts.auth]
type = "password"
username = "admin"
password_env = "NIFI_PASSWORD"
EOF

# Authenticate
export NIFI_PASSWORD=adminpassword123
nifictl login

# Check status
nifictl status

# Get a specific processor
nifictl processors get-processor <processor-id>

# Use JSON output
nifictl processors get-processor <id> -o json

# Pipe to jq
nifictl processors get-processor <id> | jq '.component.name'
```

## Configuration

Config file: `~/.nifictl/config.toml` (override with `--config` or `NIFICTL_CONFIG`).

The URL is the scheme, host and port, for example `https://nifi:8443`. URLs with a username or
password are refused. Redirects are not followed, so your password cannot end up on another server.

### Auth types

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

### Other context fields

| Field | Meaning |
|-------|---------|
| `insecure` | Skip TLS verification (development only). Does not apply if `--url` or `NIFI_URL` names another server. |
| `ca_cert_path` | Extra CA certificate in PEM format |
| `proxied_entities_chain` | Value for the `X-ProxiedEntitiesChain` header |
| `version_strategy` | What to do with an unsupported NiFi version: `strict` (default), `closest` or `latest` |

### Context management

```bash
nifictl config view               # show config
nifictl config contexts           # list contexts
nifictl config use-context prod   # switch context
nifictl config delete-context old # remove context
```

### Precedence

Flags win over environment variables, which win over the active context, which wins over defaults.
The environment variables are `NIFI_URL`, `NIFI_USERNAME`, `NIFI_PASSWORD` and `NIFI_TOKEN`.
A password you supply with `--password` or `NIFI_PASSWORD` replaces the one from the context.

A context that you name with `--context` beats the environment variables. Variables that you set for
one server are therefore never sent to another. Only if the context has no password of its own is
`NIFI_PASSWORD` used. Flags still win.

> **Note:** `--password` works but is hidden from `--help`, because other local users can read
> command-line flags. Prefer `NIFI_PASSWORD`, the context's `password_env` or the prompt.

### Interactive login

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

### Token expiry

`login` prints a warning if the new token expires within one hour:

```
warning: token expires in 42m
```

When the token has expired, commands log in with the password if there is one. Otherwise run
`nifictl login` again.

## Output formats

| Flag | Format |
|------|--------|
| `-o auto` | A table in a terminal, JSON when piped (default) |
| `-o json` | Indented JSON |
| `-o json-compact` | One-line JSON |
| `-o yaml` | YAML |
| `-o raw` | Same as `json-compact` |

Endpoints that return text or binary data ignore this flag. Their response is printed unchanged,
so you can redirect it to a file.

## Shell completions

```bash
nifictl completions bash > ~/.bash_completion.d/nifictl
nifictl completions zsh > ~/.zfunc/_nifictl
nifictl completions fish > ~/.config/fish/completions/nifictl.fish
```

Run this again after you upgrade `nifictl`.

## Waiting for state transitions (`--wait`)

Many NiFi changes take effect some time after the request returns. With `--wait`, these commands
poll until the change is done and then print the final result:

| Command | Waits for |
|---------|-----------|
| `processors update-run-status <id> --wait` | The processor reaches the `state` in the body (`RUNNING`, `STOPPED` or `DISABLED`) |
| `controller-services update-run-status <id> --wait` | The service reaches the `state` in the body (`ENABLED` or `DISABLED`) |
| `parameter-contexts submit-parameter-context-update <context-id> --wait` | The update is complete |
| `provenance submit-provenance-request --wait` | The query is finished |

The default timeout is 30 seconds. Change it with `--wait-timeout`, for example `--wait-timeout=2m`.

States that a component only passes through cannot be waited for. These are `RUN_ONCE` for
processors, and `ENABLING` and `DISABLING` for controller services.

Example:

```bash
nifictl processors update-run-status proc-1 \
    --body '{"state":"RUNNING"}' \
    --wait --wait-timeout=60s
```

## Shortcut commands

| Command | Description |
|---------|-------------|
| `nifictl login` | Log in and cache the token |
| `nifictl logout` | Revoke the cached token on the server and delete it. If the server cannot be reached, a warning tells you that the token stays valid until it expires. |
| `nifictl status` | Show the name, version and build of the NiFi server |

### Process group commands (`ops`)

These commands change every component in a process group with one request.

| Command | NiFi endpoint |
|---------|---------------|
| `nifictl ops start-pg <pg-id>` | `PUT /flow/process-groups/{id}` (state: RUNNING) |
| `nifictl ops stop-pg <pg-id>` | `PUT /flow/process-groups/{id}` (state: STOPPED) |
| `nifictl ops enable-services <pg-id>` | `PUT /flow/process-groups/{id}/controller-services` (state: ENABLED) |
| `nifictl ops disable-services <pg-id>` | `PUT /flow/process-groups/{id}/controller-services` (state: DISABLED) |

By default the commands return as soon as NiFi accepts the request. With `--wait` they return when
the whole group has reached the new state. If that takes longer than `--wait-timeout`, the command
fails.

### Moving flows between NiFi instances

| Command | Effect |
|---------|--------|
| `nifictl flow export <pg-id> [--output-file <file>] [--include-referenced-services] [--include-component-state]` | Saves the flow definition as JSON, to stdout unless you pass `--output-file`. `--include-component-state` requires NiFi 2.10.0+. |
| `nifictl flow import <parent-pg-id> <file> [--name <name>]` | Creates a new process group under `<parent-pg-id>` from the file. |
| `nifictl flow replace <pg-id> <file> [--stop-first] [--dry-run] [-y]` | Overwrites the contents of `<pg-id>`. Asks for confirmation unless you pass `--yes`. |

The file option is called `--output-file` because `--output` selects the output format.

**Running components.** NiFi can replace the flow of a running group. It stops the processors that
the new flow changes and does not start them again. With `--stop-first`, `nifictl` stops the whole
group, waits until it has stopped (at most `--wait-timeout`), replaces the flow and then starts the
whole group. It does so even if the group was stopped before. If a step fails after the stop, a
warning tells you which state the group is in.

**Parameter contexts.** A flow refers to parameter contexts by name. If they do not exist on the
target, NiFi returns an error. Create them first with `nifictl parameter-contexts`.

#### Example: copy a flow from dev to prod

```bash
# 1. Export from the source environment
nifictl --context dev flow export "$PG_ID" --output-file flow.json

# 2a. Apply to the target as a new child PG under a parent
nifictl --context prod flow import "$TARGET_PARENT_ID" flow.json --name imported

# 2b. Or replace an existing PG, stopping it first
nifictl --context prod flow replace "$TARGET_PG_ID" flow.json --stop-first --yes
```

## Dry-run and confirmations

### `--dry-run`

With `--dry-run`, `nifictl` prints the request it would send and exits with code 0. It does not
contact the server, so no login is needed. This also works for commands that only read. The
`flow` shortcut commands print it to stderr, all others to stdout. `login`,
`logout`, `status` and `config` ignore the flag.

```bash
$ nifictl --dry-run ops stop-pg abc-123
DRY RUN, would send:
  PUT https://nifi:8443/nifi-api/flow/process-groups/abc-123
  Body:
  {
    "id": "abc-123",
    "state": "STOPPED"
  }
```

### Confirmations

Some commands prompt before acting:

| Command | Prompt |
|---------|--------|
| Any `<resource> delete-*` generated command | `About to delete <Resource> resource 'id=...'. Continue? [y/N]:` |
| `ops stop-pg <pg-id>` | `About to stop all processors in process group '<pg-id>'. Continue? [y/N]:` |
| `ops disable-services <pg-id>` | `About to disable all controller services in process group '<pg-id>'. Continue? [y/N]:` |
| `flow replace <pg-id> <file>` | `About to replace contents of process group '<pg-id>'. Continue? [y/N]:` |

Other commands never ask.

### `--yes` / `-y`

`--yes` skips the question. Without a terminal, a command that would ask fails with exit code 1
unless you pass `--yes`:

```
error: refusing to run destructive command without --yes in non-interactive mode
```

### Flag interactions

| Combination | Behaviour |
|-------------|-----------|
| `--dry-run` + a command that asks | Prints the request without asking |
| `--dry-run` + `--wait` | Prints the request and what it would wait for |
| `--yes` + `--dry-run` | `--yes` has no effect |

Example with `--dry-run` and `--wait`:

```bash
$ nifictl --dry-run --wait processors update-run-status proc-1 --body '{"state":"RUNNING"}'
DRY RUN, would send:
  PUT https://nifi:8443/nifi-api/processors/proc-1/run-status
  Body:
  {
    "state": "RUNNING"
  }
  + would then wait for processor 'proc-1' state=RUNNING (timeout=30s)
```

## Generated commands

Each group in the NiFi API is a subcommand, and each endpoint is a command below it. The names match
the method names in `nifi-rust-client`, with dashes instead of underscores. Use `--help` to list
them:

```bash
nifictl processors get-processor <id>
nifictl processors delete-processor <id>
nifictl processors update-processor <id> --body-file processor.json
nifictl process-groups get-process-groups <parent-id>
nifictl flow search-cluster --q "my processor"
nifictl controller-services get-controller-service <id>
```

### Old subcommand names

Some subcommands had different names in earlier releases. The old names still work as aliases:

| Old | New |
|---|---|
| `controller_services` | `controller-services` |
| `datatransfer` | `data-transfer` |
| `flowfilequeues` | `flow-file-queues` |
| `inputports` | `input-ports` |
| `outputports` | `output-ports` |
| `parametercontexts` | `parameter-contexts` |
| `parameterproviders` | `parameter-providers` |
| `processgroups` | `process-groups` |
| `provenanceevents` | `provenance-events` |
| `remoteprocessgroups` | `remote-process-groups` |
| `reportingtasks` | `reporting-tasks` |
| `sitetosite` | `site-to-site` |
| `systemdiagnostics` | `system-diagnostics` |

## NiFi versions

One `nifictl` binary works with all supported NiFi versions. It detects the server version when it
connects. If the server does not have an endpoint, the error names the endpoint and the version.

## Troubleshooting

Some errors come with a hint:

| Condition | Hint |
|-----------|------|
| HTTP 401 | `run 'nifictl login'` |
| HTTP 403 | `user lacks the required NiFi policy; check /users in the UI` |
| HTTP 404 | `verify the id; use 'nifictl <resource> --help' to find list-style verbs, or 'nifictl status' for the NiFi version` |
| TLS handshake / certificate error | `pass --insecure for dev environments only` |

If a body file is not valid JSON, the error gives the file name, line and column.

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Any other error |
| 2 | Invalid config file or command-line usage |
| 3 | File or terminal I/O error |
| 4 | HTTP 401, not logged in |
| 5 | HTTP 403, missing permission |
| 6 | HTTP 404, not found |
| 7 | HTTP 409, conflict |
