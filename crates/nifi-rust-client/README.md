# nifi-rust-client

[![CI](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml/badge.svg)](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/nifi-rust-client.svg)](https://crates.io/crates/nifi-rust-client)
[![Docs.rs](https://docs.rs/nifi-rust-client/badge.svg)](https://docs.rs/nifi-rust-client)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](https://github.com/maltesander/nifi-rust-client/blob/main/LICENSE)
![MSRV: 1.88](https://img.shields.io/badge/MSRV-1.88-blue.svg)

A Rust client for the [Apache NiFi](https://nifi.apache.org) 2.x REST API. Every endpoint is a typed
async method, generated from NiFi's own OpenAPI specs. One client works with all supported NiFi
versions.

```bash
cargo add nifi-rust-client
cargo add tokio --features macros,rt-multi-thread
```

```rust,no_run
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::types::ProcessorDtoState;

#[tokio::main]
async fn main() -> Result<(), nifi_rust_client::NifiError> {
    let client = NifiClientBuilder::new("https://nifi.example.com:8443")?.build()?;
    client.login("admin", "password").await?;

    let processor = client.processors().get_processor("processor-id").await?;
    if let Some(component) = processor.component {
        println!("{:?} is running: {}", component.name, component.state == Some(ProcessorDtoState::Running));
    }
    Ok(())
}
```

Methods are grouped as in NiFi's own API: `client.flow()`, `client.processors()`,
`client.processgroups()` and so on. The
[full list](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/struct.NifiClient.html) is on
docs.rs.

## NiFi versions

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

[NIFI_API_CHANGES.md](https://github.com/maltesander/nifi-rust-client/blob/main/NIFI_API_CHANGES.md)
lists what changed in each version.

By default you get the API of the newest version, and it also works with older servers. Methods and
fields that came later say so in their documentation, for example "Since NiFi 2.9.0". If you call
such a method on an older server, you get `NifiError::UnsupportedEndpoint` before anything is sent.

If you know the oldest server that you have to support, choose its feature. Your code then does not
compile if it uses anything newer:

<!-- DEPENDENCY_EXAMPLE_START -->
```toml
[dependencies]
nifi-rust-client = "0.19"

# Or only the API that NiFi 2.6.0 has:
nifi-rust-client = { version = "0.19", default-features = false, features = ["nifi-2-6-0"] }
```
<!-- DEPENDENCY_EXAMPLE_END -->

- **Fields** are almost always `Option`, because NiFi may leave them out. The
  [`require!`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/macro.require.html) macro
  turns a missing one into an error.
- **Enums** keep values that this client does not know as `Unknown(String)`.
- **Structs** get new fields when NiFi does. Finish struct literals with `..Default::default()` and
  patterns with `..`, so that your code still compiles after an upgrade.

## Logging in

`login` gets a token that NiFi accepts for up to 12 hours. For programs that run longer, set an auth
provider. The client then logs in again when the token has expired and repeats the request:

```rust,no_run
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::config::auth::EnvPasswordAuth;
use nifi_rust_client::config::retry::RetryPolicy;

# async fn example() -> Result<(), nifi_rust_client::NifiError> {
let client = NifiClientBuilder::new("https://nifi.example.com:8443")?
    .auth_provider(EnvPasswordAuth::new()) // NIFI_USERNAME and NIFI_PASSWORD
    .retry_policy(RetryPolicy::default()) // repeat temporary errors, off by default
    .build()?;
client.authenticate().await?;
# Ok(())
# }
```

There are also providers for a fixed password or token, and you can write your own. Client
certificates, proxies, timeouts and the largest accepted response are set on the
[builder](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/struct.NifiClientBuilder.html).

## More

| Topic | Where |
|---|---|
| Wait until a processor has started or a request has finished | [`wait`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/wait/) |
| Start, stop or enable everything in a process group | [`bulk`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/bulk/) |
| Read the flow history page by page | [`pagination`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/pagination/) |
| Download large content without keeping it in memory | [`streaming`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/streaming/) |
| Auth providers, saved tokens and clusters | [`config::auth`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/config/auth/) |
| What is retried | [`RetryPolicy`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/config/retry/struct.RetryPolicy.html) |
| Errors | [`NifiError`](https://docs.rs/nifi-rust-client/latest/nifi_rust_client/enum.NifiError.html) |
| Complete programs | [examples](https://github.com/maltesander/nifi-rust-client/tree/main/crates/nifi-rust-client/examples) |
| Upgrading | [UPGRADING.md](https://github.com/maltesander/nifi-rust-client/blob/main/UPGRADING.md) |
| A command-line tool | [`nifictl`](https://crates.io/crates/nifictl) |

Good to know:

- Redirects are not followed, because they could send your password to another server.
- A NiFi that is only reachable under a path of a proxy is not supported.
- The code is generated while the crate is compiled. Nothing is downloaded.

## License

Apache-2.0
