# Upgrading

What you may have to change when you upgrade. The full list of changes is in
[CHANGELOG.md](CHANGELOG.md).

## 0.19.0

### nifi-rust-client

There is one client now. It works with all supported NiFi versions, so static and dynamic mode are
gone. Most changes are renames that the compiler points out.

**Cargo features.** `nifi-x-y-z` now means "all API up to this version" instead of "exactly this
version", and `dynamic` is gone.

| You had | Use |
|---|---|
| `features = ["dynamic"]`, with or without `default-features = false` | No features. The default covers all versions. |
| `default-features = false, features = ["nifi-2-9-0"]` | The same. It is now the oldest server you support, and newer servers work too. |

If you used dynamic mode:

| 0.18 | 0.19 |
|---|---|
| `DynamicClient` | `NifiClient` |
| `builder.build_dynamic()` | `builder.build()` |
| `dynamic::types::X`, `dynamic::api::X` | `types::X`, `api::X` |
| `wait::processor_state_dynamic` and all other `_dynamic` functions | The same name without `_dynamic` |
| `client.detected_version()`, `client.detect_version().await` | `client.server_version().await?`. It asks the server once. `login` does not do it any more. |
| `client.cluster_node_id()` | `client.cluster_node_id().await?`. It asks the server every time and returns errors, so keep the ID if you need it often. |
| `DynamicClient::new(client)`, `from_client(client)`, `client.inner()` | Not needed, it is the same client |
| `client.supports(Endpoint::X)` | Compare `server_version()`, or call the method and handle `UnsupportedEndpoint` |
| `builder.version_strategy(..)` | Delete it. A server that is newer than the client works and logs a warning. |
| `NifiError::UnsupportedVersion` | Gone, see the line above |

If you used static mode:

| 0.18 | 0.19 |
|---|---|
| `v2_9_0::types::X`, `v2_9_0::api::X` | `types::X`, `api::X` |
| Any method worked if the feature had it | A method that the server is too old for returns `UnsupportedEndpoint`. To check this, the client reads the server version before the first call of a method that not every version has. |

**Enums** are the same type everywhere, also in fields that were `Option<String>` in dynamic mode:

```rust
// Dynamic mode before
if component.state.as_deref() == Some("RUNNING") {}
component.state = Some("STOPPED".to_string());
let state = ProcessorDtoState::from_wire("RUNNING"); // Option<ProcessorDtoState>

// Now
if component.state == Some(ProcessorDtoState::Running) {}
component.state = Some(ProcessorDtoState::Stopped);
let state = ProcessorDtoState::from("RUNNING"); // ProcessorDtoState

// If you want to keep working with text
let state: String = component.state.map(String::from).unwrap_or_default();
let state: Option<&str> = component.state.as_ref().map(|s| s.as_str());
component.state = Some("STOPPED".into());
```

- They have a new variant `Unknown(String)` for values this client does not know. A `match` needs a
  `_` arm, because new NiFi versions add values.
- They are not `Copy` any more. Use `.clone()` or borrow them.
- They have no `Default`. Leave the field `None` or name a value. The exceptions are
  `ConnectableDtoType`, `ConnectionEntitySourceType` and `ConnectionEntityDestinationType`, whose
  fields are required. Always set them, because the default is an empty text that NiFi rejects.
- `NifiError::UnsupportedEnumVariant` is gone. The server checks values that it does not know.

**Structs** are no longer `#[non_exhaustive]` in dynamic mode, so you can write literals. End them
with `..Default::default()` and patterns with `..`. Otherwise your code stops compiling when a new
NiFi version, or a feature that another crate enables, adds a field. Clippy now suggests literals
(`field_reassign_with_default`) where you assign the fields one by one.

**Arguments.** A method now has the parameters of all versions. If you used an older version in static
mode, `get_flow_metrics` and `export_process_group` can have one more, for which you can pass `None`. In dynamic mode, the two `DELETE` methods for `/data-transfer` transactions lost their body.

**Errors.** `UnsupportedEndpoint` and `UnsupportedQueryParam` have the fields `server_version` and
`available` instead of `version`, `detected_version` and `supported_in`. `InvalidServerVersion` is
new.

### nifictl

- **The credentials of a context are only sent to the `url` of that context.** With `--url` or
  `NIFI_URL` for another server, the command fails unless you pass credentials for that server.
  Before, that server got the password or token of the context.
- **`version_strategy`** in a context has no effect and causes a warning. Delete the line.
- **Invalid enum values** in flags are found before anything else. The exit code is 2 instead of 1,
  and `--help` lists the possible values.

### nifi-openapi-gen

- `GenerateConfig::dynamic` and `GenerateConfig::from_cargo_env` are gone.
- `generate_client` takes no config. It writes `api/`, `types/` and `newest.rs` instead of one
  directory per version.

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
