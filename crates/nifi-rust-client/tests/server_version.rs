#![allow(clippy::unwrap_used)]
//! Reading the version of the server and the ID of a cluster node.

mod common;

use nifi_rust_client::{NifiClient, NifiError};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn about(version: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "about": { "version": version } }))
}

async fn mount(server: &MockServer, at: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(format!("/nifi-api{at}")))
        .respond_with(response)
        .mount(server)
        .await;
}

#[tokio::test]
async fn version_is_read_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(about("2.9.0"))
        .expect(1)
        .mount(&server)
        .await;
    let client = common::client_with_token(&server).await;

    let calls = (0..10).map(|_| {
        let client = client.clone();
        tokio::spawn(async move { client.server_version().await })
    });
    for call in calls.collect::<Vec<_>>() {
        assert_eq!(call.await.unwrap().unwrap().to_string(), "2.9.0");
    }
}

#[tokio::test]
async fn accepts_suffixes() {
    for (reported, expected) in [
        ("2.9.0", (2, 9)),
        ("2.9.0-SNAPSHOT", (2, 9)),
        ("2.10.0-RC1", (2, 10)),
        ("2.9", (2, 9)),
        ("2.3.0.4.10.0.0-147", (2, 3)),
    ] {
        let server = MockServer::start().await;
        mount(&server, "/flow/about", about(reported)).await;
        let version = common::client(&server).server_version().await.unwrap();
        assert_eq!((version.major, version.minor), expected, "{reported}");
    }
}

#[tokio::test]
async fn rejects_text_that_is_not_a_version() {
    for reported in ["abc", "", "2", "2.x.0"] {
        let server = MockServer::start().await;
        mount(&server, "/flow/about", about(reported)).await;
        let error = common::client(&server).server_version().await.unwrap_err();
        assert!(
            matches!(&error, NifiError::InvalidServerVersion { version } if version == reported),
            "{reported}: {error}"
        );
    }
}

#[tokio::test]
async fn failure_is_not_cached() {
    let server = MockServer::start().await;
    Mock::given(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(403))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    mount(&server, "/flow/about", about("2.9.0")).await;
    let client = common::client(&server);

    assert!(matches!(
        client.server_version().await,
        Err(NifiError::Forbidden { .. })
    ));
    assert_eq!(client.server_version().await.unwrap().minor, 9);
}

async fn cluster(summary: Value, nodes: ResponseTemplate) -> (MockServer, NifiClient) {
    let server = MockServer::start().await;
    let summary = ResponseTemplate::new(200).set_body_json(json!({ "clusterSummary": summary }));
    mount(&server, "/flow/cluster/summary", summary).await;
    mount(&server, "/controller/cluster", nodes).await;
    let client = common::client(&server);
    (server, client)
}

#[tokio::test]
async fn cluster_node_id_is_the_first_connected_node() {
    let nodes = json!({ "cluster": { "nodes": [
        { "nodeId": "a", "status": "DISCONNECTED" },
        { "nodeId": "b", "status": "CONNECTED" },
        { "nodeId": "c", "status": "CONNECTED" },
    ]}});
    let (_server, client) = cluster(
        json!({ "clustered": true }),
        ResponseTemplate::new(200).set_body_json(nodes),
    )
    .await;
    assert_eq!(
        client.cluster_node_id().await.unwrap().as_deref(),
        Some("b")
    );
}

#[tokio::test]
async fn cluster_node_id_is_none_for_a_standalone_server() {
    let (_server, client) =
        cluster(json!({ "clustered": false }), ResponseTemplate::new(500)).await;
    assert_eq!(client.cluster_node_id().await.unwrap(), None);
}

#[tokio::test]
async fn cluster_node_id_returns_errors() {
    let (_server, client) = cluster(json!({ "clustered": true }), ResponseTemplate::new(403)).await;
    assert!(matches!(
        client.cluster_node_id().await,
        Err(NifiError::Forbidden { .. })
    ));
}
