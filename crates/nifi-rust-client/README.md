# nifi-rust-client

[![CI](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml/badge.svg)](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/nifi-rust-client.svg)](https://crates.io/crates/nifi-rust-client)
[![Docs.rs](https://docs.rs/nifi-rust-client/badge.svg)](https://docs.rs/nifi-rust-client)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](https://github.com/maltesander/nifi-rust-client/blob/main/LICENSE)
![MSRV: 1.88](https://img.shields.io/badge/MSRV-1.88-blue.svg)

Idiomatic Rust client for the Apache NiFi 2.x REST API.

Every NiFi REST endpoint is available as a typed method. The API is generated from NiFi's official OpenAPI specs when you build the crate. Pick a feature flag and build. There is no separate generation step.

## Supported NiFi Versions

<!-- SUPPORTED_VERSIONS_START -->
| NiFi Version | Feature flag | Endpoints | Types | Changes |
|---|---|---|---|---|
| 2.13.0 | `nifi-2-13-0` | 380 | 452 | ⚠️ breaking · +3 endpoints, -1 type, +11 fields vs 2.12.0 |
| 2.12.0 | `nifi-2-12-0` | 377 | 453 | +1 endpoint vs 2.11.0 |
| 2.11.0 | `nifi-2-11-0` | 376 | 453 | +20 endpoints, +15 types, +1 field vs 2.10.0 |
| 2.10.0 | `nifi-2-10-0` | 356 | 438 | +4 endpoints, +1 type vs 2.9.0 |
| 2.9.0 | `nifi-2-9-0` | 352 | 437 | +35 endpoints, +32 types, +10 fields vs 2.8.0 |
| 2.8.0 | `nifi-2-8-0` | 317 | 405 | +2 fields, +2 enum values vs 2.7.2 |
| 2.7.2 | `nifi-2-7-2` | 317 | 405 | +17 endpoints, +10 types, +8 fields vs 2.6.0 |
| 2.6.0 | `nifi-2-6-0` | 300 | 395 | — |
<!-- SUPPORTED_VERSIONS_END -->

API changes per version: [NIFI_API_CHANGES.md](../../NIFI_API_CHANGES.md)

## Modes

### Static mode (default)

For applications that target one NiFi version, such as a deployment pipeline. The compiler checks your code against that version's API, and your IDE can complete everything.

When you upgrade NiFi, change the feature flag. Keep `default-features = false`: the default feature selects the latest NiFi version, and static mode allows only one version at a time.

<!-- STATIC_FEATURE_EXAMPLE_START -->
```toml
[dependencies]
nifi-rust-client = { version = "0.17", default-features = false, features = ["nifi-2-13-0"] }
```
<!-- STATIC_FEATURE_EXAMPLE_END -->

<!-- STATIC_RUST_EXAMPLE_START -->
```rust
let client = NifiClientBuilder::new("https://nifi:8443")?.build()?;
client.login("admin", "password").await?;

// Fully typed: `proc` is a v2_13_0::types::ProcessorEntity
let proc = client.processors().get_processor("id").await?;
```
<!-- STATIC_RUST_EXAMPLE_END -->

### Dynamic mode

For tools that talk to several NiFi versions, such as a dashboard or a CLI. The client detects the server version at login and exposes one API that covers all supported versions.

<!-- DYNAMIC_FEATURE_EXAMPLE_START -->
```toml
[dependencies]
nifi-rust-client = { version = "0.17", features = ["dynamic"] }
```
<!-- DYNAMIC_FEATURE_EXAMPLE_END -->

```rust
use nifi_rust_client::dynamic::types::DiagnosticLevel;

let client = NifiClientBuilder::new("https://nifi:8443")?
    .build_dynamic()?;

// login() authenticates AND auto-detects the NiFi version.
client.login("admin", "password").await?;
if let Some(version) = client.detected_version() {
    println!("Connected to NiFi {version}");
}

// Enum query params are typed. This asks for verbose diagnostics per node.
let diag = client.systemdiagnostics()
    .get_system_diagnostics(Some(true), Some(DiagnosticLevel::Verbose), None)
    .await?;
```

**IDE autocompletion:** enable the `dynamic` feature in your IDE. For VS Code, add this to `.vscode/settings.json`:

```json
{ "rust-analyzer.cargo.features": ["dynamic"] }
```

To switch back to static mode, set `"rust-analyzer.cargo.noDefaultFeatures": true` and `"rust-analyzer.cargo.features": ["nifi-2-13-0"]` (or your target version).

Reach each API group through a method on the client, as in static mode. Path parameters are plain method arguments:

```rust
let analysis = client
    .controller_services()
    .analyze_configuration("service-id", &body)
    .await?;
```

Before each call, the client checks that the connected NiFi version supports the endpoint. If it does not, you get `NifiError::UnsupportedEndpoint`. Setting a query parameter that the server does not support returns `NifiError::UnsupportedQueryParam`. Leaving it as `None` is always fine.

Almost every field is an `Option<T>`. A field is non-optional only if the spec marks it as required in every supported version.

Dynamic types are `#[non_exhaustive]`, because new NiFi versions add fields. Use `..` when you destructure them. To build one, start from `Default::default()` and assign the fields you need.

### Version resolution strategies

The strategy decides what happens when the server runs a NiFi version that this crate does not support exactly:

| Strategy | Behavior | Use case |
|----------|----------|----------|
| `Strict` | Requires the same major.minor version, otherwise returns an error. Default. | Production: ensure API compatibility |
| `Closest` | Uses the nearest minor version. On a tie, the lower one. | Dev/testing: tolerate minor mismatches |
| `Latest` | Uses the highest supported minor version. | Prototyping: always use newest API surface |

No strategy crosses a major version (for example NiFi 1.x to 2.x). `Closest` and `Latest` log a warning with the detected and the chosen version.

Configure via `NifiClientBuilder::version_strategy()`:

```rust
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::dynamic::VersionResolutionStrategy;

let client = NifiClientBuilder::new("https://nifi:8443")?
    .version_strategy(VersionResolutionStrategy::Closest)
    .build_dynamic()?;
```

### When to use which

| Scenario | Mode |
|---|---|
| CI/CD pipeline targeting one NiFi cluster | Static |
| Custom processor deployment tool | Static |
| Library wrapping specific NiFi features | Static |
| Monitoring dashboard across NiFi clusters | Dynamic |
| CLI tool for ad-hoc NiFi administration | Dynamic |
| Migration tool between NiFi versions | Dynamic |

## Creating a client

```rust
use std::time::Duration;
use nifi_rust_client::NifiClientBuilder;
use url::Url;

let client = NifiClientBuilder::new("https://nifi.example.com:8443")?
    .timeout(Duration::from_secs(60))
    .connect_timeout(Duration::from_secs(10))
    .proxy(Url::parse("http://proxy.internal:3128")?)
    .build()?;

client.login("admin", "password").await?;
```

### Builder options

| Method | Argument | Description |
|--------|----------|-------------|
| `NifiClientBuilder::new(url)` | `&str` | Scheme, host and port, for example `https://nifi:8443`. Any path is ignored, so a NiFi behind a proxy path prefix is not supported. |
| `.timeout(d)` | `Duration` | Total request timeout (connect + transfer) |
| `.connect_timeout(d)` | `Duration` | TCP connect-only timeout |
| `.proxy(url)` | `Url` | Proxy for all traffic (HTTP and HTTPS) |
| `.http_proxy(url)` | `Url` | Proxy for HTTP traffic only |
| `.https_proxy(url)` | `Url` | Proxy for HTTPS traffic only |
| `.danger_accept_invalid_certs(b)` | `bool` | Skip TLS verification (development only) |
| `.add_root_certificate(pem)` | `&[u8]` | Trust an extra PEM-encoded CA certificate. Can be called several times. |
| `.auth_provider(p)` | `impl AuthProvider` | Enable auto token refresh on 401 |
| `.client_identity_pem(pem)` | `&[u8]` | mTLS client certificate and key in PEM format. Returns `Result`, so add `?`. |
| `.proxied_entities_chain(s)` | `impl Into<String>` | Set the `X-ProxiedEntitiesChain` header. Returns `Result`, so add `?`. |
| `.retry_policy(p)` | `RetryPolicy` | Retry temporary errors with backoff |
| `.request_id_header(name)` | `Option<impl Into<String>>` | Send a new UUID with every request under this header |
| `.version_strategy(s)` | `VersionResolutionStrategy` | Version fallback for dynamic client: `Strict` (default), `Closest`, `Latest` |
| `.build()` | — | Returns `Result<NifiClient, NifiError>` |
| `.build_dynamic()` | — | Returns `Result<DynamicClient, NifiError>` (requires `dynamic` feature) |

## Authentication

`login()` sends your credentials to NiFi and keeps the returned token (a JWT). Every later request sends it as `Authorization: Bearer <token>`.

### Auth providers

An auth provider lets the client log in again by itself. When a request gets a 401, the client re-authenticates and retries it once:

```rust,no_run
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::config::auth::PasswordAuth;

let client = NifiClientBuilder::new("https://nifi:8443")?
    .auth_provider(PasswordAuth::new("admin", "password"))
    .build()?;

// Initial authentication
client.authenticate().await?;

// If a token expires mid-session, the client automatically
// re-authenticates and retries the request.
let about = client.flow().get_about_info().await?;
```

Read credentials from environment variables (`NIFI_USERNAME`, `NIFI_PASSWORD`):

```rust,no_run
use nifi_rust_client::config::auth::EnvPasswordAuth;

let client = NifiClientBuilder::new("https://nifi:8443")?
    .auth_provider(EnvPasswordAuth::new()) // reads NIFI_USERNAME, NIFI_PASSWORD
    .build()?;
```

Use a pre-obtained JWT token (e.g. from an OIDC flow or vault):

```rust,no_run
use nifi_rust_client::config::auth::StaticTokenAuth;

let client = NifiClientBuilder::new("https://nifi:8443")?
    .auth_provider(StaticTokenAuth::new("my-jwt-token"))
    .build()?;

client.authenticate().await?; // installs the token without contacting the server
```

For anything else, such as a Kerberos or OIDC exchange, implement the `AuthProvider` trait.

### Token management

You can save the token and reuse it after a restart:

```rust,no_run
use std::fs;

// `client.token()` returns `Option<Zeroizing<String>>`. It derefs to `&str`
// and wipes its memory when dropped.
if let Some(token) = client.token().await {
    fs::write("nifi-token.txt", &*token)?;
}

// On the next run, restore the token instead of logging in.
let token = fs::read_to_string("nifi-token.txt")?;
client.set_token(token).await;
```

NiFi tokens last at most 12 hours. For LDAP and Kerberos logins you can shorten this with
`Authentication Expiration` in NiFi's `login-identity-providers.xml`. Calls made with an expired
token return `NifiError::Unauthorized`. With an auth provider configured, the client logs in again
for you. Otherwise call `login()` again:

```rust,no_run
use nifi_rust_client::NifiError;

match client.flow().get_about_info().await {
    Err(NifiError::Unauthorized { .. }) => {
        client.login("admin", "password").await?;
        // retry the original call
    }
    other => { other?; }
}
```

### Logging out

`logout()` invalidates the token on the server and always clears the local copy, even if the server returns an error:

```rust
client.logout().await?;
// client.token() is now None
```

### Cluster / load balancer deployments

In a NiFi 2.x cluster, a token issued by one node is valid on all nodes. You can point the client
at a plain round-robin load balancer. Sticky sessions are not needed:

```rust,no_run
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::config::auth::PasswordAuth;

let client = NifiClientBuilder::new("https://nifi-loadbalancer:8443")?
    .auth_provider(PasswordAuth::new("admin", "password"))
    .build()?;

// The login may go to node 1 and later calls to node 2. The token is valid on both.
client.authenticate().await?;
let about = client.flow().get_about_info().await?;
```

If a node briefly rejects a token while the cluster rotates its keys, the client logs in again and
retries the request.

### Client methods

| Method | Description |
|--------|-------------|
| `client.login(user, pass)` | Log in with `POST /access/token` and store the token |
| `client.authenticate()` | Authenticate using the configured auth provider |
| `client.logout()` | Invalidate the token with `DELETE /access/logout` and clear the local copy |
| `client.token()` | Return the current token as `Option<Zeroizing<String>>` (async) |
| `client.set_token(token)` | Use an existing token. Accepts `String` or `Zeroizing<String>` (async). |

### Request correlation

The client can send a new UUID with every request, so you can match client and server logs.
The same UUID is recorded on the request's tracing span:

```rust
use nifi_rust_client::NifiClientBuilder;

# async fn example() -> Result<(), nifi_rust_client::NifiError> {
let client = NifiClientBuilder::new("https://nifi.example.com:8443")?
    .request_id_header(Some("X-Request-Id"))
    .build()?;
# Ok(())
# }
```

This is off by default. You can use any header name. `X-Request-Id` and `X-Correlation-Id` are common.

## Streaming binary downloads

Every endpoint that returns binary data has two methods. The plain one returns the whole body as
`Vec<u8>`. The one ending in `_stream` returns a `BytesStream`, so you can process large downloads
in chunks. See `examples/streaming_download.rs`.

Retries only apply until the response starts. If the connection breaks during a streamed download,
the stream ends with an error.

## Redirects

The client does not follow redirects, because that would send request bodies, including the login
password, to another server. A redirect gives `NifiError::Api` with its status and target.

## Retry policy

By default the client does not retry failed requests, except to refresh an expired token when an
auth provider is configured. To retry temporary errors with increasing delays:

```rust,no_run
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::config::retry::RetryPolicy;
use std::time::Duration;

let client = NifiClientBuilder::new("https://nifi:8443")?
    .retry_policy(RetryPolicy {
        max_retries: 3,
        initial_backoff: Duration::from_millis(500),
        max_backoff: Duration::from_secs(10),
    })
    .build()?;
```

What is retried depends on the request, because repeating a `POST` could create something twice:

| Request | Retried on |
|---|---|
| `GET`, `PUT`, `DELETE` | Network errors, HTTP 408, 429 and every 5xx status |
| `POST` | Failure to connect, HTTP 429 and 503 |

Other errors, such as 400, 404 and 409, are returned immediately. So is a response that is not
valid JSON, because asking again would not help.

If a retried request gets a 401 and an auth provider is configured, the client refreshes the token
and continues.

## Pagination

`GET /flow/history` returns results in pages. `HistoryPaginator` walks them for you, one page or
one action at a time:

```rust
use nifi_rust_client::{NifiClientBuilder, NifiError};
use nifi_rust_client::pagination::{flow_history, HistoryFilter};

async fn example() -> Result<(), NifiError> {
    let client = NifiClientBuilder::new("https://nifi.example.com:8443")?.build()?;
    client.login("admin", "adminpassword123").await?;

    // Filter by user and ask for pages of 100.
    let filter = HistoryFilter {
        user_identity: Some("admin".to_string()),
        ..HistoryFilter::default()
    };
    let mut pag = flow_history(&client, filter, 100);

    // Page-at-a-time:
    while let Some(page) = pag.next_page().await? {
        for action in page {
            println!("{action:?}");
        }
    }

    // Or item-at-a-time (buffers one page internally):
    let mut pag = flow_history(&client, HistoryFilter::default(), 100);
    while let Some(action) = pag.next().await? {
        println!("{action:?}");
    }
    Ok(())
}
```

In dynamic mode, use `flow_history_dynamic(&client, filter, page_size)`. It works the same way.

If a response lacks `actions` or `total`, the paginator returns `NifiError::MissingField`. Each page request follows the client's retry policy.

## Waiting and bulk actions

Many NiFi changes take effect some time after the request returns. The helpers in
`nifi_rust_client::wait` poll until the change is done or a timeout expires:

```rust,no_run
use std::time::Duration;
use nifi_rust_client::wait::{self, ProcessorTargetState, WaitConfig};

async fn example(client: nifi_rust_client::NifiClient) -> Result<(), nifi_rust_client::NifiError> {
    let processor = wait::processor_state(
        &client,
        "processor-id",
        ProcessorTargetState::Running,
        WaitConfig {
            timeout: Duration::from_secs(60),
            poll_interval: Duration::from_millis(250),
            ..Default::default()
        },
    ).await?;
    Ok(())
}
```

These helpers wait for a component to reach a state:

- `processor_state`: running, stopped or disabled.
- `controller_service_state`: enabled or disabled.
- `process_group_state`: every component in the group is running or stopped.
- `process_group_controller_services_state`: every controller service in the group is enabled or
  disabled. This includes child groups, but not services inherited from parent groups. When enabling,
  services that NiFi reports as `INVALID` are not waited for.

These helpers wait for a request that NiFi processes in the background. They can delete the
finished request afterwards (`WaitConfig::cleanup`):

- Parameter contexts: `parameter_context_update`, `parameter_context_validation`.
- Provenance: `provenance_query`, `provenance_lineage`.
- FlowFile queues: `flowfile_drop`, `flowfile_listing`.
- Process groups: `empty_all_connections`.
- Config verification: `processor_verify_config`, `controller_service_verify_config`,
  `reporting_task_verify_config`, `parameter_provider_verify_config`,
  `flow_analysis_rule_verify_config`.
- Parameter providers: `parameter_provider_apply_parameters`.
- Versioned flows: `versioned_flow_update`, `versioned_flow_revert`.

On timeout, all return `NifiError::Timeout { operation }`.

`nifi_rust_client::bulk` starts, stops, enables or disables everything in a process group with one
request:

```rust,no_run
use nifi_rust_client::bulk;

async fn example(client: nifi_rust_client::NifiClient) -> Result<(), nifi_rust_client::NifiError> {
    bulk::start_process_group(&client, "group-id").await?;
    bulk::enable_all_controller_services(&client, "group-id").await?;
    Ok(())
}
```

Both modules also have a `*_dynamic` version of each function for use with `DynamicClient`.

## Resource accessors

Methods are grouped the same way as in NiFi's own API. Each group is a method on the client:

```rust
client.flow().get_about_info().await?;
client.processors().get_processor("some-id").await?;
client.processgroups().get_process_group("root").await?;
```

<!-- RESOURCE_ACCESSORS_START -->
| Accessor | Resource | 2.6.0 | 2.7.2 | 2.8.0 | 2.9.0 | 2.10.0 | 2.11.0 | 2.12.0 | 2.13.0 |
|----------|----------|-------|-------|-------|-------|-------|-------|-------|-------|
| `client.access()` | Access | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `client.authentication()` | Authentication | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| `client.connections()` | Connections | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `client.connectors()` | Connectors | — | — | — | 31 | 34 | 46 | 47 | 49 |
| `client.controller()` | Controller | 39 | 46 | 46 | 46 | 46 | 46 | 46 | 46 |
| `client.controller_services()` | Controller services | 13 | 14 | 14 | 14 | 14 | 14 | 14 | 14 |
| `client.counters()` | Counters | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `client.datatransfer()` | Data transfer | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 |
| `client.flow()` | Flow | 60 | 63 | 63 | 67 | 67 | 67 | 67 | 68 |
| `client.flowfilequeues()` | Flow file queues | 8 | 8 | 8 | 8 | 8 | 8 | 8 | 8 |
| `client.funnels()` | Funnels | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `client.inputports()` | Input ports | 4 | 5 | 5 | 5 | 5 | 5 | 5 | 5 |
| `client.labels()` | Labels | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `client.outputports()` | Output ports | 4 | 5 | 5 | 5 | 5 | 5 | 5 | 5 |
| `client.parametercontexts()` | Parameter contexts | 14 | 14 | 14 | 14 | 14 | 14 | 14 | 14 |
| `client.parameterproviders()` | Parameter providers | 15 | 16 | 16 | 16 | 16 | 16 | 16 | 16 |
| `client.policies()` | Policies | 5 | 5 | 5 | 5 | 5 | 5 | 5 | 5 |
| `client.processgroups()` | Process groups | 34 | 34 | 34 | 34 | 34 | 34 | 34 | 34 |
| `client.processors()` | Processors | 14 | 15 | 15 | 15 | 15 | 18 | 18 | 18 |
| `client.provenance()` | Provenance | 7 | 7 | 7 | 7 | 7 | 7 | 7 | 7 |
| `client.provenanceevents()` | Provenance events | 6 | 6 | 6 | 6 | 6 | 6 | 6 | 6 |
| `client.remoteprocessgroups()` | Remote process groups | 10 | 11 | 11 | 11 | 11 | 11 | 11 | 11 |
| `client.reportingtasks()` | Reporting tasks | 11 | 12 | 12 | 12 | 12 | 12 | 12 | 12 |
| `client.resources()` | Resources | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| `client.sitetosite()` | Site to site | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2 |
| `client.snippets()` | Snippets | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `client.systemdiagnostics()` | System diagnostics | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2 |
| `client.tenants()` | Tenants | 11 | 11 | 11 | 11 | 11 | 11 | 11 | 11 |
| `client.versions()` | Versions | 14 | 14 | 14 | 14 | 15 | 20 | 20 | 20 |

> Each number is how many endpoints the accessor has in that NiFi version. A dash means the version does not have it.
<!-- RESOURCE_ACCESSORS_END -->

## Error handling

All methods return `Result<T, NifiError>`:

| Variant | Meaning |
|---|---|
| `Unauthorized { message }` | HTTP 401 (expired token, bad credentials) |
| `Forbidden { message }` | HTTP 403 (missing permission) |
| `NotFound { message }` | HTTP 404 (the resource does not exist) |
| `Conflict { message }` | HTTP 409 (for example, the component is running) |
| `Api { status, message }` | Any other error status |
| `Http { source }` | Network error, or a response that could not be read |
| `Auth { message }` | Logging in failed. A temporary failure (HTTP 408, 429 or 5xx) is `Api`. |
| `Timeout { operation }` | A `wait::` helper ran out of time |
| `MissingField { path }` | A field you required with `require!` was `None` |
| `Configuration { message }` | Invalid client configuration, or a path parameter that is `.` or `..` |
| `InvalidBaseUrl { source }` | The base URL could not be parsed |
| `InvalidCertificate { source }` | The CA certificate is not valid |
| `UnsupportedVersion { detected }` | Dynamic mode: this NiFi version is not supported |
| `UnsupportedEndpoint { endpoint, version }` | Dynamic mode: the server does not have this endpoint |
| `UnsupportedQueryParam { endpoint, param, detected_version, supported_in }` | Dynamic mode: the server does not support a query parameter you set |
| `UnsupportedEnumVariant { variant, type_name, version }` | An enum value is not supported in this NiFi version |

Helper methods:

- `err.status_code()` returns the HTTP status, if there is one.
- `err.is_retryable()` tells you whether the error looks temporary. The client applies the stricter
  `POST` rules from [Retry policy](#retry-policy) on top of this.

### Extracting required fields from `Option<T>`

Most dynamic-mode fields are `Option<T>`, because not every NiFi version sends them. The
`require!` macro and the `RequireField` trait turn a missing field into an error, so you do not
need long chains of `.ok_or_else()`:

```rust
use nifi_rust_client::{require, NifiClientBuilder, NifiError, RequireField};

async fn example() -> Result<(), NifiError> {
    let client = NifiClientBuilder::new("https://nifi.example.com:8443")?
        .build_dynamic()?;
    client.login("admin", "adminpassword123").await?;

    let pg = client.processgroups().get_process_group("root").await?;

    // The macro follows the fields and puts the full path into the error.
    // If a field is missing you get NifiError::MissingField { path: "component.name" }.
    let name: &String = require!(pg.component.name);
    println!("root process group: {name}");

    // The same with the trait. Here you pass the path yourself.
    let component = pg.component.require("component")?;
    let _name_again: &String = component.name.require("component.name")?;

    Ok(())
}
```

The macro returns a reference (`&T`), so clone the value if you need to own it. It uses `?`
internally, so the surrounding function must return a `Result` with `NifiError`.

Both also work in static mode.

## Tests

[tests/COVERAGE.md](../../tests/COVERAGE.md) lists which additions of each NiFi version have an integration test.
