#![allow(clippy::unwrap_used)]
//! One client for every NiFi version: what it asks the server before a call.

mod common;

use nifi_rust_client::{NifiClient, NifiError, types};
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A server that reports `version` and answers every other `GET` with `{}`.
async fn nifi(version: &str) -> (MockServer, NifiClient) {
    let server = MockServer::start().await;
    common::mount_version(&server, version).await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .with_priority(10)
        .mount(&server)
        .await;
    let client = common::client_with_token(&server).await;
    (server, client)
}

async fn paths(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests.iter().map(|r| r.url.path().to_string()).collect()
}

#[tokio::test]
async fn old_endpoint_sends_no_version_request() {
    let (server, client) = nifi("2.6.0").await;
    client.processors().get_processor("p").await.unwrap();
    assert_eq!(paths(&server).await, ["/nifi-api/processors/p"]);
}

#[cfg(feature = "nifi-2-9-0")]
#[tokio::test]
async fn newer_endpoint_checks_once_for_concurrent_calls() {
    let (server, client) = nifi("2.9.0").await;
    let calls: Vec<_> = (0..10)
        .map(|_| {
            let client = client.clone();
            tokio::spawn(async move { client.connectors().get_connector("c").await })
        })
        .collect();
    for call in calls {
        call.await.unwrap().unwrap();
    }
    let paths = paths(&server).await;
    let about = paths.iter().filter(|p| p.ends_with("/flow/about")).count();
    assert_eq!((about, paths.len()), (1, 11));
}

#[cfg(feature = "nifi-2-9-0")]
#[tokio::test]
async fn newer_endpoint_on_old_server_is_refused_before_the_request() {
    let (server, client) = nifi("2.8.0").await;
    let error = client.connectors().get_connector("c").await.unwrap_err();
    assert!(
        matches!(&error, NifiError::UnsupportedEndpoint { endpoint, server_version, .. }
            if endpoint == "GET /connectors/{id}" && server_version.minor == 8),
        "{error}"
    );
    assert!(error.to_string().contains("2.9 or newer"), "{error}");
    assert_eq!(paths(&server).await, ["/nifi-api/flow/about"]);
}

/// The parameter came with 2.7.2, the endpoint exists since 2.6.0. This has to
/// compile with every feature.
#[tokio::test]
async fn newer_param_on_old_server_is_refused() {
    let (server, client) = nifi("2.6.0").await;
    let metrics = |strategy| {
        let client = client.clone();
        async move {
            client
                .flow()
                .get_flow_metrics("JSON", None, None, None, None, strategy)
                .await
        }
    };

    metrics(None).await.unwrap();
    assert_eq!(paths(&server).await, ["/nifi-api/flow/metrics/JSON"]);

    let strategy = types::FlowMetricsReportingStrategy::AllComponents;
    let error = metrics(Some(strategy)).await.unwrap_err();
    assert!(
        matches!(&error, NifiError::UnsupportedQueryParam { param, .. }
            if param == "flowMetricsReportingStrategy"),
        "{error}"
    );
    assert_eq!(paths(&server).await.len(), 2);
}

#[tokio::test]
async fn newer_param_is_sent_to_a_newer_server() {
    let (server, client) = nifi("2.99.0").await;
    Mock::given(query_param(
        "flowMetricsReportingStrategy",
        "ALL_COMPONENTS",
    ))
    .respond_with(ResponseTemplate::new(200).set_body_string("sent"))
    .with_priority(1)
    .mount(&server)
    .await;
    let strategy = types::FlowMetricsReportingStrategy::AllComponents;
    let body = client
        .flow()
        .get_flow_metrics("JSON", None, None, None, None, Some(strategy))
        .await
        .unwrap();
    assert_eq!(body, b"sent");
}

/// A user who may not read `/flow/about` can still use everything that needs no
/// version check.
#[tokio::test]
async fn unreadable_version_only_affects_calls_that_need_it() {
    let server = MockServer::start().await;
    Mock::given(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(path("/nifi-api/processors/p"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    let client = common::client_with_token(&server).await;

    client.processors().get_processor("p").await.unwrap();
    let strategy = types::FlowMetricsReportingStrategy::AllComponents;
    let error = client
        .flow()
        .get_flow_metrics("JSON", None, None, None, None, Some(strategy))
        .await
        .unwrap_err();
    assert!(matches!(error, NifiError::Forbidden { .. }), "{error}");
}

#[tokio::test]
async fn login_sends_only_the_token_request() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201).set_body_string("jwt"))
        .mount(&server)
        .await;
    common::client(&server).login("u", "p").await.unwrap();
    assert_eq!(paths(&server).await, ["/nifi-api/access/token"]);
}

/// Fields that every version requires are not optional.
#[test]
fn required_fields_are_plain_values() {
    let dto = types::ConnectableDto::default();
    assert_eq!(dto.id, "");
    assert_eq!(dto.r#type.as_str(), "");
    assert!(dto.name.is_none());
}
