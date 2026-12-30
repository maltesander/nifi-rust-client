#![allow(clippy::unwrap_used)]
//! Reading the version of the server and the ID of a cluster node.

mod common;

use std::time::Duration;

use nifi_rust_client::config::auth::PasswordAuth;
use nifi_rust_client::{NifiClient, NifiClientBuilder, NifiError, Version};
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

/// The text comes from the server and ends up in logs.
#[tokio::test]
async fn version_text_is_limited_and_has_no_control_characters() {
    let long = "a".repeat(100_000);
    for reported in [
        format!("9.9.9-{long}"),
        format!("x\u{1b}[2J\nforged {long}"),
    ] {
        let server = MockServer::start().await;
        mount(&server, "/flow/about", about(&reported)).await;
        let error = common::client(&server).server_version().await.unwrap_err();
        assert!(matches!(error, NifiError::InvalidServerVersion { .. }));
        let message = error.to_string();
        assert!(message.len() < 400, "{} bytes", message.len());
        assert!(!message.contains(char::is_control), "{message:?}");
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

/// A rejected password must not be sent again for every waiting call, which could
/// lock the account.
#[tokio::test]
async fn concurrent_calls_send_a_wrong_password_once() {
    let server = MockServer::start().await;
    let expired = ResponseTemplate::new(401).set_delay(Duration::from_millis(50));
    mount(&server, "/flow/about", expired).await;
    Mock::given(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(400).set_body_string("wrong password"))
        .expect(1)
        .mount(&server)
        .await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .auth_provider(PasswordAuth::new("admin", "wrong"))
        .build()
        .unwrap();
    client.set_token("expired".to_string()).await;

    for result in ten_calls(&client).await {
        assert!(matches!(result, Err(NifiError::Auth { .. })), "{result:?}");
    }
}

#[tokio::test]
async fn concurrent_calls_do_not_wait_for_each_failure() {
    let server = MockServer::start().await;
    let unavailable = ResponseTemplate::new(503).set_delay(Duration::from_millis(300));
    mount(&server, "/flow/about", unavailable).await;
    let client = common::client(&server);

    let started = std::time::Instant::now();
    assert!(ten_calls(&client).await.iter().all(Result::is_err));
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_millis(1500), "{elapsed:?}");
}

async fn ten_calls(client: &NifiClient) -> Vec<Result<Version, NifiError>> {
    let calls: Vec<_> = (0..10)
        .map(|_| {
            let client = client.clone();
            tokio::spawn(async move { client.server_version().await })
        })
        .collect();
    let mut results = Vec::new();
    for call in calls {
        results.push(call.await.unwrap());
    }
    results
}
