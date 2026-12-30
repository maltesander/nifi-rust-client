//! Dynamic mode must send the same HTTP method and body as static mode.

#![cfg(feature = "dynamic")]
#![allow(clippy::unwrap_used)]

use nifi_rust_client::NifiClientBuilder;
use nifi_rust_client::dynamic::DynamicClient;
use nifi_rust_client::dynamic::types::{ComponentStateEntity, CreateActiveRequestEntity};
use wiremock::matchers::{body_bytes, body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn client_on(server: &MockServer) -> DynamicClient {
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "about": { "version": "2.8.0", "title": "NiFi" }
        })))
        .mount(server)
        .await;
    let inner = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .build()
        .unwrap();
    DynamicClient::from_client(inner).await.unwrap()
}

#[tokio::test]
async fn post_with_json_body_returning_text_is_sent_as_post() {
    let server = MockServer::start().await;
    let client = client_on(&server).await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/versions/active-requests"))
        .and(body_json(serde_json::json!({ "processGroupId": "pg-1" })))
        .respond_with(ResponseTemplate::new(200).set_body_string("request-id"))
        .expect(1)
        .mount(&server)
        .await;

    let mut body = CreateActiveRequestEntity::default();
    body.process_group_id = Some("pg-1".to_string());
    let id = client
        .versions()
        .create_version_control_request(&body)
        .await
        .unwrap();

    assert_eq!(id, "request-id");
}

#[tokio::test]
async fn post_with_binary_body_returning_text_is_sent_as_post() {
    let server = MockServer::start().await;
    let client = client_on(&server).await;
    Mock::given(method("POST"))
        .and(path(
            "/nifi-api/data-transfer/input-ports/port-id/transactions/tx-id/flow-files",
        ))
        .and(header("content-type", "application/octet-stream"))
        .and(body_bytes(b"hello".to_vec()))
        .respond_with(ResponseTemplate::new(202).set_body_string("12345"))
        .expect(1)
        .mount(&server)
        .await;

    let checksum = client
        .datatransfer()
        .receive_flow_files("port-id", "tx-id", b"hello".to_vec())
        .await
        .unwrap();

    assert_eq!(checksum, "12345");
}

#[tokio::test]
async fn unset_envelope_field_is_omitted_from_the_request_body() {
    let server = MockServer::start().await;
    let client = client_on(&server).await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/processors/p-1/state/clear-requests"))
        .and(body_json(serde_json::json!({})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;

    client
        .processors()
        .clear_state("p-1", &ComponentStateEntity::default())
        .await
        .unwrap();
}
