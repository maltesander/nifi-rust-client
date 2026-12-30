# Upgrading

What you may have to change when you upgrade. The full list of changes is in
[CHANGELOG.md](CHANGELOG.md).

## 0.18.0

All three crates now share one version. `nifictl` jumps from 0.6 to 0.18, and `nifi-openapi-gen` from
0.16 to 0.18.

### nifi-rust-client

- **Redirects are not followed.** They could send the login password to another server. A redirect
  is now `NifiError::Api` with its status and target. Use the final URL as base URL.
- **`POST` requests are retried less.** With a retry policy they are repeated only if no connection
  was made, or on HTTP 429 and 503. Before, a retry could create a component twice.
- **Invalid JSON is never retried,** and `is_retryable()` returns `false` for it.
- **Temporary login failures** (HTTP 408, 429 and 5xx) are `NifiError::Api` instead of
  `NifiError::Auth`.
- **`.` and `..` as path parameters** give `NifiError::Configuration`.
- **`wait::process_group_controller_services_state`** ignores services inherited from parent groups
  and includes those of child groups. Invalid services no longer block it on
  NiFi 2.6, where they stay in `ENABLING`.
- **Dynamic mode** leaves unset fields in request envelopes out instead of sending `null`.
- **Tracing:** one `nifi_request` span replaces the spans of the single helpers.

### nifictl

- **Log in once more.** Cached tokens now belong to one server and user, so old ones are not used.
- **Credentials:** flags beat environment variables, which beat the active context. A context named
  with `--context` beats the variables.
- **`logout`** also revokes the token on the server.
- **`insecure = true`** applies only to the URL of its own context, not to one given with `--url`.
- **URLs with a username or password** are refused.
- **`--dry-run`** also covers commands that only read, and prints `DRY RUN, would send:`.
- **A missing `--config` file or `--context`** is an error.
- **More output:** some commands that printed nothing now print the response. Text and binary
  responses ignore `--output`.
- **`flow replace`** returns the exit codes 4 to 7 for HTTP errors, like all other commands.
- **`--wait-timeout`** does not accept days. Write `24h` instead of `1d`.

### nifi-openapi-gen

- The `generate` binary no longer reads `NIFI_VERSION` and `NIFI_API_SPEC`.
- The generator stops on more spec shapes that it does not know.
