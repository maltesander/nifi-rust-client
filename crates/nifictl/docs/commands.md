# Commands

Details that do not fit into `--help`.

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

# 2a. Create a new process group on the target
nifictl --context prod flow import "$TARGET_PARENT_ID" flow.json --name imported

# 2b. Or replace an existing group, stopping it first
nifictl --context prod flow replace "$TARGET_PG_ID" flow.json --stop-first --yes
```

## Waiting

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
| Every resource command that sends a `DELETE` request: `delete-*`, `remove-*` and some others such as `terminate-processor` | `About to delete <Resource> resource 'id=...'. Continue? [y/N]:` |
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

## Troubleshooting

Some errors come with a hint:

| Condition | Hint |
|-----------|------|
| HTTP 401 | `run 'nifictl login'` |
| HTTP 403 | `user lacks the required NiFi policy; check /users in the UI` |
| HTTP 404 | `verify the id; use 'nifictl <resource> --help' to find list-style verbs, or 'nifictl status' for the NiFi version` |
| TLS handshake / certificate error | `pass --insecure for dev environments only` |

If a body file is not valid JSON, the error gives the file name, line and column.

## Old subcommand names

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
