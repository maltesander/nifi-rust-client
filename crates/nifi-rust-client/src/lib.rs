//! An idiomatic Rust client for the [Apache NiFi](https://nifi.apache.org) 2.x
//! REST API.
//!
//! Every NiFi endpoint is a typed method. One client works with all supported NiFi
//! versions, from 2.6 on.
//!
//! ```no_run
//! use nifi_rust_client::NifiClientBuilder;
//!
//! # async fn example() -> Result<(), nifi_rust_client::NifiError> {
//! let client = NifiClientBuilder::new("https://nifi.example.com:8443")?.build()?;
//! client.login("admin", "adminpassword123").await?;
//!
//! let about = client.flow().get_about_info().await?;
//! println!("Connected to NiFi {:?}", about.version);
//! # Ok(())
//! # }
//! ```
//!
//! ## NiFi versions
//!
//! By default you get the API of the newest NiFi version. API that not every
//! version has says so in its documentation, for example "Since NiFi 2.9.0".
//! Calling it on a server without it returns [`NifiError::UnsupportedEndpoint`] or
//! [`NifiError::UnsupportedQueryParam`] before the request is sent.
//!
//! If you know which version you target, let the compiler check that you use
//! nothing newer:
//!
//! <!-- DEPENDENCY_EXAMPLE_START -->
//! ```toml
//! [dependencies]
//! nifi-rust-client = "0.19"
//!
//! # Or only the API that NiFi 2.6.0 has:
//! nifi-rust-client = { version = "0.19", default-features = false, features = ["nifi-2-6-0"] }
//! ```
//! <!-- DEPENDENCY_EXAMPLE_END -->
//!
//! A version feature stands for all API up to that version. If several are
//! enabled, the highest one counts. This also applies if another crate in your
//! build enables it.
//!
//! New NiFi versions add fields and enum values. So that your code still compiles
//! after an upgrade, or when another crate enables a higher feature:
//!
//! - End struct literals with `..Default::default()` and patterns with `..`.
//! - Give a `match` on an enum a `_` arm. Values that this client does not know
//!   are kept in the variant `Unknown`.
//!
//! To learn the version of the server, call [`NifiClient::server_version`]. A
//! server that is newer than this crate works too, but logs a warning.
//!
//! ## Entry points
//!
//! - [`NifiClientBuilder`] — construct a client with timeouts, proxies, TLS
//!   options, credential providers, and retry policy.
//! - [`NifiClient`] — the client handle itself. Resource accessors like
//!   `.flow()`, `.processors()`, etc. return borrowed resource structs.
//! - [`NifiError`] — `#[non_exhaustive]` error type with typed variants
//!   (`Unauthorized`, `Forbidden`, `NotFound`, `Conflict`,
//!   `UnsupportedEndpoint`, etc.) and helpers like `status_code()` and
//!   `is_retryable()`.
//! - [`AuthProvider`] and its impls (`PasswordAuth`, `EnvPasswordAuth`,
//!   `StaticTokenAuth`) in the [`config::auth`] module, used with
//!   [`NifiClientBuilder::auth_provider`] to enable auto-refresh on 401.
//! - [`config::retry::RetryPolicy`] — exponential-backoff retry on transient
//!   errors, configured via [`NifiClientBuilder::retry_policy`].
//! - [`wait`] — poll until a component has reached a state or a request has
//!   finished.
//! - [`bulk`] — start, stop or enable everything in a process group.
//! - [`pagination`] — read the flow history page by page.
//! - [`streaming`] — download large content in chunks.
//! - [`require!`] — turn a missing field into an error.
//!
//! ## Running examples
//!
//! ```bash
//! NIFI_URL=https://localhost:8443 \
//! NIFI_USERNAME=admin NIFI_PASSWORD=adminpassword123 \
//! cargo run --example basic
//! ```
//!
//! All examples accept the same environment variables. See `examples/` in
//! the repository for the full set.
//!
//! ## Feature flags
//!
//! | Feature | Purpose |
//! |---|---|
//! <!-- NIFI_FEATURE_FLAGS_START -->
//! | `nifi-2-6-0`, `nifi-2-7-2`, `nifi-2-8-0`, `nifi-2-9-0`, `nifi-2-10-0`, `nifi-2-11-0`, `nifi-2-12-0`, `nifi-2-13-0` | All API up to this NiFi version. The latest version is the default. |
//! <!-- NIFI_FEATURE_FLAGS_END -->
//!
//! Without a feature you get the API of the oldest supported version.

#![warn(missing_docs)]

/// Client builder: configure timeouts, TLS, credentials, and retry before connecting.
pub mod builder;
pub mod bulk;
/// The connected client handle and resource accessor methods.
pub mod client;
/// Server-quirk compatibility shims (e.g. [`FlexibleString`] for date-time
/// fields that some NiFi versions emit as numbers despite the spec).
pub mod compat;
/// Configuration types: credential providers and retry policy.
pub mod config;
/// Error type returned by all client operations.
pub mod error;
pub mod pagination;
mod require;
pub mod streaming;
mod url;
mod version;
pub mod wait;
pub use builder::NifiClientBuilder;
pub use bytes::Bytes;
pub use client::NifiClient;
pub use compat::FlexibleString;
pub use config::auth::AuthProvider;
pub use error::NifiError;
pub use require::RequireField;
// The type that `NifiClient::server_version` returns.
pub use semver::Version;
pub use streaming::BytesStream;
// Re-exported so consumers of [`NifiClient::token`] / [`NifiClient::set_token`]
// can name the wrapper without taking a direct dependency on the `zeroize` crate.
pub use zeroize::Zeroizing;

// The generated modules `api` and `types`.
include!(concat!(env!("OUT_DIR"), "/generated_lib.rs"));

/// Compiles the examples in the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
