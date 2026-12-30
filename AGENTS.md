# AGENTS

## Project Overview

`nifi-rust-client` is an idiomatic Rust client library for the Apache NiFi 2.x REST API.
Each supported NiFi version has a Cargo feature. The default is the latest version under
`crates/nifi-openapi-gen/specs/`.

## Workspace Structure

```
crates/
  nifi-openapi-gen/           # Code generator, runs from the client's build.rs
    src/                      # Module list: see the crate's README
    scripts/fetch-nifi-spec.sh
    specs/x.y.z/              # nifi-api.json and fn_names.txt per supported version
    tests/                    # Parser and emitter tests
  nifi-rust-client/           # The library
    build.rs                  # Generates the API into $OUT_DIR
    src/
      client.rs, builder.rs, error.rs           # Hand-written core
      config/{auth,retry}.rs                    # Auth providers and retry policy
      dynamic/{strategy,client}.rs              # Dynamic mode, copied into $OUT_DIR
      pagination.rs, wait.rs, bulk.rs           # Workflow helpers
      streaming.rs, compat.rs                   # BytesStream and FlexibleString
      require.rs, url.rs                        # require! macro and URL helpers
    tests/*.rs                # Hand-written wiremock tests
  nifictl/                    # The CLI, uses the client in dynamic mode
tests/                        # Integration tests (need Docker, not published)
  docker-compose.yml, run.sh, run-matrix.sh, COVERAGE.md, tests/*.rs
```

## Architecture

### Client Design

`NifiClient` holds the HTTP client, base URL, and auth token. Private generic helpers do
all HTTP plumbing (auth, error mapping, deserialization); public endpoint methods are
one-liners that delegate.

The helpers in `client.rs` are `pub(crate)`. Their names are the HTTP verb plus what differs:
`_void` (no response body), `_no_body` (no request body), `_with_query`, `_text`, `_bytes`,
`_bytes_stream`, `_octet_stream` and `_multipart`.

All helpers go through `NifiClient::build_request`. It adds the auth header,
`X-ProxiedEntitiesChain` and the optional request id, and logs exactly one
`tracing::debug!(method, path, "NiFi API request")`. **Helpers and resource methods must NOT log the
request again.**

Exception: `login` does not use `build_request`, because there is no token yet and the body is a
form. It logs for itself and calls `apply_request_id` directly.

### Streaming binary downloads

Every endpoint with response body `application/octet-stream` or `*/*` has two
methods:

- `download_nar(id) -> Result<Vec<u8>, NifiError>` — returns the whole body.
- `download_nar_stream(id) -> Result<BytesStream, NifiError>` — returns chunks.

`BytesStream = Pin<Box<dyn Stream<Item = Result<Bytes, NifiError>> + Send>>` is re-exported
from the crate root with `bytes::Bytes`. Adapt to `tokio::io::AsyncRead` via
`tokio_util::io::StreamReader`.

**Retries:** see [Retry policy](#retry-policy). They stop once the response has started. If the
connection breaks during the download, the stream ends with an error.

Both methods share one `Endpoint::FOO` entry, so the version check in dynamic mode covers both.

### Retry policy

- `GET`, `PUT` and `DELETE` are retried on network errors, 408, 429 and every 5xx status.
- `POST` is retried only if the connection could not be made, or on 429 and 503. In all other cases
  NiFi may already have done the work, and a second request could create a duplicate.
- A response that is not valid JSON is never retried.
- Without `retry_policy(...)` there are no retries, except one after a 401 if an auth provider is set.

### Pagination helpers

Live in `crates/nifi-rust-client/src/pagination.rs`. `HistoryPaginator` covers `GET /flow/history`
(offset and count). It has two constructors: `flow_history(&NifiClient, …)` for static mode and
`flow_history_dynamic(&DynamicClient, …)` behind `#[cfg(feature = "dynamic")]`. For a new paged
endpoint, add a constructor in the same file. The generator does not need to change.

### Workflow helpers

`src/wait.rs` polls until a component reaches a state or an async request is done. `src/bulk.rs`
starts, stops, enables or disables a whole process group. The client README lists all functions.

When you add one, follow the existing pattern:

- a free function that takes `&NifiClient`, and a `_dynamic` sibling behind
  `#[cfg(feature = "dynamic")]`;
- `wait::` functions take a `WaitConfig` and return `NifiError::Timeout { operation }` on timeout;
- async requests are `POST`, then `GET` until done, then a `DELETE` if `WaitConfig::cleanup` is set.
  A failed `DELETE` is logged and otherwise ignored;
- `process_group_controller_services_state` does not wait for `INVALID` services when enabling.

### Resource Struct Pattern

The API surface mirrors NiFi's tag grouping. Each resource borrows the client and adds
methods for its tag:

```rust
pub struct Flow<'a> { client: &'a NifiClient }
pub struct Processors<'a> { client: &'a NifiClient }
// …
client.flow().get_about_info().await?;
client.processors().get_processor("some-id").await?;
```

The structs and types are **fully generated** from the OpenAPI specs by `nifi-openapi-gen`. This
happens in `build.rs`, and the result goes to `$OUT_DIR` (not in git). To change them, edit
`crates/nifi-openapi-gen/src/`. To update the README tables and other files in the repo, run
`cargo run -p nifi-openapi-gen`.

### Query Parameter Enum Types

OpenAPI query params with `"enum"` are emitted as typed Rust enums (not `&str`). Pipeline:

1. `parser.rs` sets `QueryParam::enum_type_name` and `QueryParamType::Enum(variants)`,
   pushes a `TypeDef { kind: TypeKind::StringEnum(variants) }` into `all_types`.
2. `emit/types.rs::emit_standalone_string_enum` generates an enum with `#[serde(rename = "WIRE")]`
   per variant and a `Display` impl. It has no `Default`, because it is always used as `Option<T>`.
3. `emit/api.rs::query_param_rust_type` returns `crate::types::TypeName`; query-building
   calls `.to_string()`.

**Naming:** type = capitalize first char of camelCase param name; variants = PascalCase per
underscore-separated word; wire value preserved via `#[serde(rename)]` + `Display`.

**Current enum query params:**

| Type | Variants |
|------|----------|
| `ParameterContextHandlingStrategy` | `KeepExisting`, `Replace` |
| `DiagnosticLevel` | `Basic`, `Verbose` |
| `FlowMetricsReportingStrategy` | `AllProcessGroups`, `AllComponents` |
| `IncludedRegistries` | `Nifi`, `Jvm`, `Bulletin`, `Connection`, `Cluster`, `VersionInfo` |

### `string + format: date-time` → `FlexibleString`

NiFi 2.6.0 emits date-time fields as strings; 2.9.0+ emits the same fields as JSON integers
(Unix millis). `Option<String>` rejects integers and the whole response fails to deserialize.

Pipeline:

1. `parser.rs::parse_field_type`: `type: string` + `format: date-time` →
   `FieldType::DateTimeStr`. Other string formats fall through to plain `Str`.
2. `emit/common.rs::field_type_to_rust`: `DateTimeStr` → `crate::compat::FlexibleString`.
   Both per-version and dynamic emitters route through this single function.
3. `compat::FlexibleString` (hand-written): transparent newtype around `String`, accepts JSON
   strings and numbers on deserialize, serializes as a string. Implements
   `Deref<Target=str>` / `Display` / `AsRef<str>` / `From<&str>` / `From<String>`. Re-exported
   as `nifi_rust_client::FlexibleString`.

If a field changes its JSON type but has no `format: date-time` (for example
`StatusHistoryDTO.generated`), it needs a per-field override, similar to
`non_additive_overrides.rs`. This does not exist yet.

### Response Types

Generated types are grouped by tag, like the API methods. They use
`#[serde(rename_all = "camelCase")]`. For JSON-envelope endpoints (e.g. `{ "about": { … } }`):
define a `pub(crate)` wrapper (`AboutEntity`) and a `pub` DTO (`AboutDto`); the API method
unwraps and returns the DTO.

#### Field-level enum helpers (dynamic mode)

In dynamic mode, DTO string-enum fields keep wire type `Option<String>` (so unknown server
values still deserialize), and a sibling helper enum is generated:

```rust
let body = ScheduleComponentsEntity {
    state: Some(ScheduleComponentsEntityState::Running.into()),
    ..Default::default()
};
if let Some(state) = entity.state.as_deref()
    .and_then(ScheduleComponentsEntityState::from_wire) { /* typed match */ }
```

Helpers are `#[non_exhaustive]`, no serde derives, expose `as_str` / `from_wire` / `Display` /
`From<T> for String`. Variants = union across supported versions, sorted alphabetically by
wire value. Static mode also exposes `as_str()` for parity.

### Authentication

NiFi 2.x uses JWTs. The client README describes the providers, mTLS, proxies, request ids and
clusters. For work on the code:

- `AuthProvider::authenticate(&self, client)` gets a token and calls `client.set_token(jwt)`.
- On a 401, the client calls `authenticate()` again and retries the request once.
- `client.login(...)` and `client.set_token(...)` are the low-level calls.

### Error Handling

`snafu`-based; all variants in `crate::error::NifiError`. Use `#[snafu(display(…))]` and
`.context(SomeSnafu)` at call sites. `unwrap` / `expect` are clippy-denied in non-test code.

A missing field always gives `NifiError::MissingField { path }`, from `RequireField::require` or the
`require!` macro. `path` is dotted, for example `component.name`. It is **not retryable**.

### Strict parsing & content-type allow-list

`nifi-openapi-gen` refuses to silently drop OpenAPI shapes. The parser **panics at build time**
with an actionable JSON-pointer message on:

- a schema `type` it hasn't seen;
- a request or response content type not in the allow-list (`crates/nifi-openapi-gen/src/content_type.rs`).

**Recognized request bodies:** `application/json`, `application/octet-stream`,
`multipart/form-data`, `application/x-www-form-urlencoded` (skipped, written by hand), `*/*` (no body).

**Recognized response bodies:** `application/json`, `text/plain`, `application/octet-stream`,
`application/xml`, `*/*`, empty.

**Multi-content-type precedence:** `application/json` wins. Hence `/site-to-site/peers` is
emitted as JSON (`PeersEntity`) even though it also advertises XML.

**When a future spec introduces a new content type:** the build panics. Add a variant to
`RequestBodyKind` / `ResponseBodyKind`, a match arm in `resolve_request_body` /
`resolve_response_body`, then fix every emitter `match` site the compiler flags. Add a new
HTTP helper in `client.rs` if needed (see `get_text`, `get_bytes`, `post_multipart`). Add a
wiremock test. **Never use a `_ =>` catch-all.** New shapes
must cause a compile error.

**When a future spec introduces a new schema `type`:** parser panics in `parse_field_type` or
the query-param parser. Add the right `FieldType` / `QueryParamType` arm in `parser.rs`.

### Method name stability

Generated method names are derived from `operationId` with any trailing `_N` collision
suffix stripped. The raw id is preserved on `Endpoint::raw_operation_id`.

Two build-time checks:

1. **Same-tag collision** — two operations in one tag generating the same name → panic.
2. **Cross-version drift** — same `(tag, method, path)` resolving to different names across
   versions → panic.

Both panics name the exact override entry to add. Overrides live in `NAMING_OVERRIDES`
(`naming_overrides.rs`), keyed by `(spec_version, raw_operationId)`. The table ships empty
and stays empty unless one of the panics fires.

A committed golden file per version at `crates/nifi-openapi-gen/specs/<version>/fn_names.txt`
lists every endpoint's resolved method name; `cargo test` re-runs the table and asserts
match. **Do not edit the golden file to get past a panic.** Fix the parser or add an override, then
regenerate.

### Inline-JSON responses (emitter correctness)

Some endpoints declare `application/json` with an inline schema (no `$ref`). An example is
`GET /process-groups/{id}/download`, whose schema is `{"type": "string"}` even though NiFi sends a
JSON object. For these the generator emits `-> Result<serde_json::Value, NifiError>` using
the matching helper, NOT the `post_void_no_body` fallback.

Both `dynamic_response_type_for` and `emit_dispatch_dynamic` (in
`crates/nifi-openapi-gen/src/emit/method.rs`) dispatch on `response_kind`, **not** on whether
`response_type` happens to be populated. Static mode is correct via
`common.rs::response_return_type`. New emitter sites that decide between a real helper and
`post_void_no_body` must mirror this. `mod emit_fix_inline_json_tests` pins the shape.

### Multipart request-body schema coverage

When a `multipart/form-data` schema declares `properties` beyond the `file` part, the parser
populates `Endpoint::multipart_fields: Vec<MultipartField>` (sorted alphabetically by wire
name for deterministic regen). Each field becomes a typed function param (`&str`, `bool`, or
`f64`, wrapped in `Option<T>` for non-required), and dispatch routes through
`NifiClient::post_multipart_with_fields`. Empty `multipart_fields` → keeps the older
`post_multipart` dispatch.

The CLI generator skips upload endpoints on purpose (`emit/cli/commands.rs::is_skipped_body_kind`).
Hand-written commands such as `porcelain::flow::import` call the library method instead.

### Path-param URL encoding (single- vs multi-segment)

Every path-param substitution is percent-encoded so a `/` or `?` in the value can't reshape
the URL. Two helpers in `src/url.rs`, selected per param by the emitter:

- `encode_path_segment` — encodes `/` → `%2F`. Default for ordinary params (UUIDs, names).
- `encode_path_multi_segment` — splits on `/`, encodes each segment, rejoins with `/`. Slashes
  are preserved as structural delimiters; `?`/`#`/`%`/space inside a segment are still encoded.

The discriminator is `PathParam::multi_segment`, set by `parser.rs::path_param_is_multi_segment`
from the OpenAPI schema `pattern`: none → single-segment; `.+`/`.*` → multi-segment; **any other
pattern panics** (strict, like the content-type allow-list, so classify new patterns explicitly).
Today the only multi-segment param is `GET /policies/{action}/{resource}`'s `{resource}`
(NiFi policy resources are paths like `process-groups/root`). The emitter wraps each param via
`emit/method.rs::path_encode_fn` in both static and dynamic modes.

### nifictl behaviour to preserve

- `--dry-run` prints the request for every generated, `ops` and `flow` command, including `GET`, and
  sends nothing.
- Flags win over environment variables, which win over the context. A supplied password replaces the
  context's password.
- The cached token belongs to one URL and username. It is not used for any other.
- Text and binary responses are printed unchanged.
- `login` warns if the token expires within one hour.
- `flow replace --stop-first` waits until the group has stopped before it replaces the flow.

### nifictl: adding a resource

The nifictl binary is split:

- `crates/nifictl/src/main.rs` — thin entry (~60 lines): tracing init, CLI parse, delegate
  to `dispatch::run`.
- `cli.rs` — every clap definition: `Cli`, `Commands` / `ConfigCommand` / `OpsCommand` /
  `FlowCommand` enums, `Flow*Args` structs.
- `dispatch.rs` — `run()`, the shared `dispatch_resource` helper, `handle_config`, config /
  context resolution, password-input helpers.

`Commands` lists every generated resource by hand. It cannot flatten `generated::GeneratedResource`,
because the hand-written `nifictl flow export|import|replace` shares the name `flow` with a
generated resource, and clap rejects duplicates. `Flow` is defined like this:

```rust
enum FlowCommand {
    Export(FlowExportArgs),
    Import(FlowImportArgs),
    Replace(FlowReplaceArgs),
    #[command(flatten)]
    Generated(generated::FlowCommand),  // → dispatch_resource
}
```

Each per-resource arm in `run()` routes via the `dispatch_uniform!` macro (one expansion per
variant) with the reconstructed `generated::GeneratedResource::<Variant>`. **A new tag means
both `Commands` in `cli.rs` AND a matching `dispatch_uniform!(cli, command, Variant)` arm in
`dispatch.rs` must grow by one.** The test `help_lists_all_generated_resources` catches drift.

The global `--output` flag (auto, json, json-compact, yaml, raw) has `global = true` and propagates everywhere.
Per-subcommand `--output` flags collide at clap parse-time. Rename to `--output-file` (as
`flow export` does) and give the `clap::Arg` a distinct `id = "..."`.

## Build & Test

| When | Command |
|------|---------|
| After small changes | `cargo check`, `cargo build` |
| After changing a module | `cargo test -p <crate> <module>` |
| Static client tests | `cargo test -p nifi-rust-client` |
| Before committing | `cargo test --workspace --exclude nifi-integration-tests` then `pre-commit run --all-files` |
| Test specific NiFi version | `cargo test -p nifi-rust-client --no-default-features --features nifi-2-9-0` |
| Test dynamic mode | `cargo test -p nifi-rust-client --features dynamic` |
| Clippy dynamic mode | `cargo clippy -p nifi-rust-client --features dynamic -- -D warnings` |

**Wiremock tests** live in `crates/nifi-rust-client/tests/` and need no Docker.

**Building in one workspace turns on `dynamic`.** `nifictl` needs that feature, and Cargo then enables
it for every crate in the same build. This removes the static API and has two effects:

- `cargo test --workspace` fails to compile the integration tests. Use
  `--exclude nifi-integration-tests`. A plain `cargo test` already skips them (`default-members`).
- The static client tests are silently skipped. Run them with `cargo test -p nifi-rust-client`.

**Integration tests** live in `tests/tests/` and require running NiFi:

```bash
./tests/run.sh                                # start → run → stop
./tests/run.sh --skip-cleanup                 # leave NiFi up after tests
./tests/run-matrix.sh                         # all supported NiFi versions
./tests/run-matrix.sh --versions=2.6.0,2.8.0  # specific versions
```

Integration env vars: `NIFI_URL` (default `https://localhost:8443`), `NIFI_USERNAME`
(default `admin`), `NIFI_PASSWORD` (default `adminpassword123`).

## Multi-Version Support

### Layout

Generated files live in `$OUT_DIR/v{major}_{minor}_{patch}/` (not in git). Each contains
`api/`, `types/`, `mod.rs`. `lib.rs` re-exports the active version under a stable public
path via `include!(concat!(env!("OUT_DIR"), "/generated_lib.rs"))`.

Naming: spec dir `x.y.z`, Rust module `vx_y_z`, Cargo feature `nifi-x-y-z`.

### Selecting a version

```toml
nifi-rust-client = { version = "...", default-features = false, features = ["nifi-x-y-z"] }
```

Keep `default-features = false`. The default feature is the latest version, and static mode allows only
one version feature.

### Dynamic mode

The `dynamic` feature compiles all supported versions and detects the running NiFi version
at runtime:

```toml
nifi-rust-client = { version = "...", features = ["dynamic"] }
```

`DynamicClient` reads the version from `/flow/about`, either in `login()` or when you call
`detect_version()`. There is **one** set of types and **one** set of methods for all versions. Each
method first calls `require_endpoint(Endpoint::FOO).await?`.

A field is non-optional only if the spec marks it as required in every version. Few schemas do
(5 in 2.13.0), so almost all fields are `Option<T>`.

The canonical emitter (`crates/nifi-openapi-gen/src/emit/dynamic/{mod,api,types,availability,index}.rs`)
uses `CanonicalSpec` and emits the files below. The build creates it with `canonicalize`.
`canonicalize_or_panic` runs only in the `generate` binary, so incompatible changes between versions
are caught by `cargo run -p nifi-openapi-gen -- --check`, not by the build.

- `$OUT_DIR/dynamic/api/<tag>.rs` — one concrete struct per tag with inherent methods
  routing through `DynamicClient::inner()`. No traits, no dispatch enums.
- `$OUT_DIR/dynamic/types/<tag>.rs` — types with the fields of all versions. String
  enums have the variants of all versions.
- `$OUT_DIR/dynamic/availability.rs` — `pub enum Endpoint` plus `ENDPOINT_AVAILABILITY` and
  `QUERY_PARAM_AVAILABILITY` const tables consulted at runtime.
- `$OUT_DIR/dynamic/mod.rs` — orchestrator that re-exports `DynamicClient`,
  `VersionResolutionStrategy`, `Endpoint`, `DetectedVersion`, `LATEST_NIFI_VERSION`.

Hand-written `DynamicClient` (`src/dynamic/client.rs`) is copied (with `strategy.rs`) into
`$OUT_DIR/dynamic/` by `build.rs`.

In both modes, path parameters are plain arguments in the order of the OpenAPI path:

```rust
let client = NifiClientBuilder::new("https://nifi:8443")?.build_dynamic()?;
client.login("admin", "password").await?;          // auth + auto-detect version
let about = client.flow().get_about_info().await?;
let analysis = client.controller_services()
    .analyze_configuration("service-id", &body).await?;
```

**Forward compatibility:** all dynamic structs and enums carry `#[non_exhaustive]`. Endpoints
that the server does not have return `NifiError::UnsupportedEndpoint`. A query parameter that the
server does not support returns `NifiError::UnsupportedQueryParam`, but only if it is set.

To extract `Option<T>` field values, use `RequireField::require` or the `require!` macro
(crate root; see `src/require.rs`). Nested extractions go through the macro so the error
path reflects the full dotted identifier chain (`"component.name"`).

#### VersionResolutionStrategy

Decides which supported version to use when there is no exact match. The variants are `Strict`
(default), `Closest` and `Latest`. The client README describes them. Only major.minor is compared,
and no strategy crosses a major version.

Implementation: `src/dynamic/strategy.rs` (hand-written enum + `resolve_version` + tests);
`detect_version()` in `DynamicClient` calls `strategy.resolve()` after `/flow/about`.
Configure via `NifiClientBuilder::version_strategy(...)` before `.build_dynamic()`.

### Adding or bumping a NiFi version

Follow the steps in the
[generator README](crates/nifi-openapi-gen/README.md#adding-a-nifi-version). Things to know:

- "Latest" always means the highest version by semver, not the newest file.
- NiFi 2.x has no top-level `.war` file. The `dist` method unpacks `nifi-<v>-bin.zip`, then
  `lib/nifi-server-nar-<v>.nar`, then `nifi-web-api-<v>.war`. If NiFi changes this layout, the script
  stops with an error.
- All fetch methods save the same `swagger.json`, which has no newline at the end. The
  `end-of-file-fixer` hook adds one on commit.

### Version-specific integration tests

Gate version-only endpoints with `#[cfg(feature)]`:

```rust
#[cfg(feature = "nifi-x-y-z")]
#[tokio::test]
#[ignore]
async fn test_endpoint_only_in_x_y_z() { … }
```

### Integration test override registry

Auto-generated endpoint-availability and field-presence tests assume `id` path params resolve
to the `"root"` sentinel and that newly added fields are populated on the stock test flow.
Some resources break those assumptions (e.g. `/connectors/{id}` has no `"root"`,
`ProvenanceEventDTO.connectorId` is conditional-by-design). Exceptions live in
`crates/nifi-openapi-gen/src/emit/integration/overrides.rs`:

- `ENDPOINT_OVERRIDES` — keyed by `EndpointScope::{Exact, Tag, PathPrefix}`. Lookup order:
  `Exact → PathPrefix → Tag`, first match wins (so `Exact` can carve a single endpoint out
  of a tag-wide skip). Today only `SkipPositiveTest { reason }`; add a `CustomSetup
  { helper_fn, reason }` variant when a fixture-creating helper can return real path values.
- `FIELD_PRESENCE_OVERRIDES` — keyed by `(type_name, field_name)` (Rust PascalCase /
  snake_case). Marks a field as conditional-by-design; positive presence test skipped,
  negative test on older versions still emitted.

Both emitters replace skipped positive tests with a `// skipped by overrides` block carrying
the reason.

**Fields that are not always set:** `cargo test -p nifi-openapi-gen` runs
`scan_new_conditional_fields` on the fields that a new version adds. It fails if a description says
something like "will not be set" and there is no `FIELD_PRESENCE_OVERRIDES` entry. On a version
bump, either add an override (with reason) or verify the stock flow really does populate it.

## Releases

`nifi-openapi-gen`, `nifi-rust-client`, and `nifictl` are released **independently**. Each
crate owns its version, changelog, tag prefix, and CI pipeline.

### Cadence

| Crate | Trigger |
|---|---|
| `nifi-openapi-gen` | New NiFi spec, emitter bug fix, codegen-override API extension |
| `nifi-rust-client` | Picks up newer `nifi-openapi-gen`, or hand-written client change |
| `nifictl` | CLI features, porcelain commands, output formatting |

### Tags

| Crate | Tag |
|---|---|
| `nifi-openapi-gen` | `gen-vX.Y.Z` |
| `nifi-rust-client` | `client-vX.Y.Z` |
| `nifictl` | `ctl-vX.Y.Z` |

`.github/workflows/release.yml` listens for all three and runs `{prefix}-test → -publish →
-release` per crate. The test job asserts the Git tag matches the crate's `Cargo.toml`
version so mismatches fail fast.

### release.py

```bash
# Generator (must publish first when gen has new commits)
python3 release/release.py gen patch --tag-message "release message"

# Then — only after gen is on crates.io — bump the build-dep on the client:
#   1. Edit crates/nifi-rust-client/Cargo.toml [build-dependencies] nifi-openapi-gen version.
#   2. Commit: chore(client): bump nifi-openapi-gen build-dep to X.Y.Z
#   3. Run:
python3 release/release.py client patch --tag-message "release message"

# nifictl is independent
python3 release/release.py ctl patch --tag-message "release message"
```

`release.py client` first hits `https://crates.io/api/v1/crates/nifi-openapi-gen/<version>`
to confirm the build-dep is published; if not, it aborts. This is the only guard against
releasing a client that depends on an unpublished generator.

### Changelogs

`crates/{nifi-openapi-gen,nifi-rust-client,nifictl}/CHANGELOG.md` — generated from
conventional commits via `git log {old-tag}..HEAD -- <crate-paths>`. A commit touching
multiple crates appears in each relevant changelog. Internal scopes (`ci`, `release`,
`rustfmt`, `rust-analyzer`) and the `chore` type are filtered out.

### First-release-under-new-scheme fallback

When `release.py` runs the first time after the prefixed-tag split there is no
`gen-v<old>` / `client-v<old>` tag yet. The script falls back to the legacy `v<old>` tag
for both git-log range and "Unreleased" compare link. Subsequent releases use the prefixed form.

### Skipping packaging checks

`release.py` runs `cargo package -p <crate> --allow-dirty` twice (pre-bump sanity check +
post-lockfile regen). Both gated on `SKIP_PACKAGE_CHECK=1` for bootstrap situations where
nothing is on crates.io yet.

## References

| Resource | URL |
|----------|-----|
| NiFi REST API docs (latest release) | <https://nifi.apache.org/nifi-docs/rest-api.html> |
| NiFi OpenAPI specs (local) | `crates/nifi-openapi-gen/specs/{version}/nifi-api.json`. Use `grep` or `python3 -c "import json…"` instead of fetching the HTML docs. |
| nipyapi (Python client, API design reference) | <https://github.com/Chaffelson/nipyapi> |
| octocrab (Rust API client, ergonomics reference) | <https://github.com/XAMPPRocky/octocrab> |
| kube-rs (Rust K8s client, domain-adjacent reference) | <https://github.com/kube-rs/kube> |
| snafu docs | <https://docs.rs/snafu> |
