#![cfg(feature = "dynamic")]
//! A failed cluster discovery must not be cached as "standalone". The next login
//! has to try again.

mod common;

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[allow(clippy::unwrap_used)]
async fn build_dynamic_client(mock: &MockServer) -> nifi_rust_client::dynamic::DynamicClient {
    let client = common::client(mock);
    nifi_rust_client::dynamic::DynamicClient::new(client)
}

#[allow(clippy::unwrap_used)]
fn about_response(version: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "about": { "title": "NiFi", "version": version }
    }))
}

/// The first login gets a 401 from cluster-summary, the second one succeeds and
/// must find the connected node.
#[tokio::test]
async fn cluster_discovery_is_retried_after_an_error() {
    let mock = MockServer::start().await;

    // /access/token used by both `login` calls.
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(200).set_body_string("jwt-token"))
        .mount(&mock)
        .await;

    // /flow/about used by version detection (both logins may call it).
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(about_response("2.9.0"))
        .mount(&mock)
        .await;

    // First /flow/cluster/summary call returns 401. wiremock checks mocks
    // in registration order; once `up_to_n_times(1)` is exhausted, the
    // subsequent 200 mount handles further requests.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/cluster/summary"))
        .respond_with(ResponseTemplate::new(401).set_body_string(""))
        .up_to_n_times(1)
        .mount(&mock)
        .await;

    // After the first 401, subsequent summary calls return clustered: true.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/cluster/summary"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "clusterSummary": { "clustered": true, "connectedToCluster": true }
        })))
        .mount(&mock)
        .await;

    // /controller/cluster: only the second login reaches it (the first
    // login bails after the 401 from summary).
    Mock::given(method("GET"))
        .and(path("/nifi-api/controller/cluster"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "cluster": {
                "nodes": [
                    { "nodeId": "node-abc", "status": "CONNECTED" }
                ]
            }
        })))
        .mount(&mock)
        .await;

    let dynamic = build_dynamic_client(&mock).await;

    // First login: discovery hits the 401-mount and silently fails.
    dynamic.login("admin", "pw").await.unwrap();
    assert!(
        dynamic.cluster_node_id().is_none(),
        "first failed discovery must NOT cache anything (cell stays empty)"
    );

    // Second login: discovery should retry and succeed, populating the cell.
    dynamic.login("admin", "pw").await.unwrap();
    assert_eq!(
        dynamic.cluster_node_id(),
        Some("node-abc"),
        "after a successful retry, cluster_node_id must reflect the discovered node"
    );
}
