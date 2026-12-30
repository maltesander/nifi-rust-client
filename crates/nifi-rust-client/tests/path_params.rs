#![cfg(not(feature = "dynamic"))]
//! Path parameters must not be able to change which endpoint is called.

mod common;

use nifi_rust_client::NifiError;
use wiremock::MockServer;

#[tokio::test]
async fn dot_segments_are_rejected_without_a_request() {
    let server = MockServer::start().await;
    let client = common::client_with_token(&server).await;

    for id in ["..", "."] {
        let err = client.processors().get_processor(id).await.unwrap_err();
        assert!(matches!(err, NifiError::Configuration { .. }), "{err:?}");
    }
    let err = client
        .policies()
        .get_access_policy_for_resource("read", "../processors/x")
        .await
        .unwrap_err();
    assert!(matches!(err, NifiError::Configuration { .. }), "{err:?}");

    assert!(server.received_requests().await.unwrap().is_empty());
}
