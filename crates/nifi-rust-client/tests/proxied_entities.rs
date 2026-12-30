#![cfg(not(feature = "dynamic"))]
mod common;

use nifi_rust_client::NifiClientBuilder;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn proxied_entities_chain_header_sent_on_requests() {
    let mock_server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .and(header("X-ProxiedEntitiesChain", "<alice><bob>"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::about_json()))
        .mount(&mock_server)
        .await;

    let client = NifiClientBuilder::new(&mock_server.uri())
        .unwrap()
        .proxied_entities_chain("<alice><bob>")
        .unwrap()
        .build()
        .unwrap();
    client.set_token("some-jwt".to_string()).await;

    let result = client.flow().get_about_info().await;
    assert!(
        result.is_ok(),
        "expected success but got: {:?}",
        result.err()
    );
}

#[tokio::test]
async fn no_proxied_entities_header_by_default() {
    let mock_server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::about_json()))
        .mount(&mock_server)
        .await;

    let client = common::client(&mock_server);
    client.set_token("some-jwt".to_string()).await;

    let result = client.flow().get_about_info().await;
    assert!(
        result.is_ok(),
        "expected success but got: {:?}",
        result.err()
    );
}
