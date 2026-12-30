# nifi-rust-client

> A Rust client and CLI for the Apache NiFi 2.x REST API.

[![CI](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml/badge.svg)](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/nifi-rust-client.svg)](https://crates.io/crates/nifi-rust-client)
[![Docs.rs](https://docs.rs/nifi-rust-client/badge.svg)](https://docs.rs/nifi-rust-client)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](https://github.com/maltesander/nifi-rust-client/blob/main/LICENSE)
![MSRV: 1.88](https://img.shields.io/badge/MSRV-1.88-blue.svg)

## Crates

| Crate | Purpose |
|---|---|
| [`nifi-rust-client`](crates/nifi-rust-client/) | The library. Use this in your application. |
| [`nifictl`](crates/nifictl/) | The command-line tool. Use this for operations and scripts. |
| [`nifi-openapi-gen`](crates/nifi-openapi-gen/) | The code generator. The library uses it at build time. |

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

API changes per version: [NIFI_API_CHANGES.md](NIFI_API_CHANGES.md)

## Quick start (library)

See [`crates/nifi-rust-client/README.md`](crates/nifi-rust-client/README.md).

## Quick start (CLI)

See [`crates/nifictl/README.md`](crates/nifictl/README.md).

## Changes

[UPGRADING.md](UPGRADING.md) says what you may have to change when you upgrade.
[CHANGELOG.md](CHANGELOG.md) lists all changes.

## Contributing

- Architecture and conventions: [AGENTS.md](AGENTS.md)
- Adding a NiFi version: [generator README](crates/nifi-openapi-gen/README.md#adding-a-nifi-version)

## Development

This repo uses [pre-commit](https://pre-commit.com) to run checks on commit, push and merge. Install
the hooks once after cloning:

```bash
pre-commit install --hook-type pre-commit --hook-type pre-push --hook-type pre-merge-commit
```

## License

Apache-2.0. See [`LICENSE`](LICENSE).
