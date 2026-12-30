//! Helpers shared by the wiremock tests. Each test file uses only some of them.
#![allow(dead_code, clippy::unwrap_used)]

use nifi_rust_client::{NifiClient, NifiClientBuilder};
use wiremock::MockServer;

/// A client for `server` with default settings and no token.
pub fn client(server: &MockServer) -> NifiClient {
    NifiClientBuilder::new(&server.uri())
        .unwrap()
        .build()
        .unwrap()
}

/// Like [`client`], with a bearer token installed.
pub async fn client_with_token(server: &MockServer) -> NifiClient {
    let client = client(server);
    client.set_token("jwt".to_string()).await;
    client
}

/// Response body of `GET /flow/about`.
pub fn about_json() -> serde_json::Value {
    serde_json::json!({
        "about": {
            "title": "NiFi",
            "version": "2.9.0",
            "uri": "https://localhost:8443/nifi-api",
            "contentViewerUrl": "../nifi-content-viewer/",
            "timezone": "UTC",
            "buildTag": "nifi-2.9.0",
            "buildTimestamp": "2024-01-01T00:00:00Z"
        }
    })
}
