//! Helpers shared by the unit tests.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::dynamic::DynamicClient;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::dry_run::CliCtx;

/// A JWT with the given JSON payload and a dummy signature.
pub fn jwt_with_payload(payload: &str) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    format!("{header}.{}.sig", URL_SAFE_NO_PAD.encode(payload))
}

/// A JWT whose `exp` claim is `exp` seconds after the Unix epoch.
pub fn jwt_expiring_at(exp: i64) -> String {
    jwt_with_payload(&format!(r#"{{"exp":{exp}}}"#))
}

/// A client connected to `mock`, which reports NiFi 2.9.0.
pub async fn dynamic_client_on(mock: &MockServer) -> DynamicClient {
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "about": { "title": "NiFi", "version": "2.9.0" }
        })))
        .mount(mock)
        .await;
    let client = NifiClientBuilder::new(&mock.uri())
        .unwrap()
        .build()
        .unwrap();
    DynamicClient::from_client(client).await.unwrap()
}

pub fn ctx(base_url: &str, dry_run: bool) -> CliCtx<'_> {
    CliCtx {
        dry_run,
        yes: true,
        base_url,
    }
}
