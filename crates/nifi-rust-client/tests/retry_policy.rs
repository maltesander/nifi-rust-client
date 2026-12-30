#![cfg(not(feature = "dynamic"))]

use std::time::Duration;

use nifi_rust_client::config::auth::PasswordAuth;
use nifi_rust_client::config::retry::RetryPolicy;
use nifi_rust_client::{NifiClientBuilder, NifiError};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn about_json() -> serde_json::Value {
    serde_json::json!({
        "about": {
            "title": "NiFi",
            "version": "2.8.0",
            "uri": "https://localhost:8443/nifi-api",
            "contentViewerUrl": "../nifi-content-viewer/",
            "timezone": "UTC",
            "buildTag": "nifi-2.8.0",
            "buildTimestamp": "2024-01-01T00:00:00Z"
        }
    })
}

fn fast_policy() -> RetryPolicy {
    RetryPolicy {
        max_retries: 3,
        initial_backoff: Duration::from_millis(10),
        max_backoff: Duration::from_millis(50),
    }
}

// -- retries on 503 then succeeds ─────────────────────────────────────────────

#[tokio::test]
async fn retries_on_503_then_succeeds() {
    let mock_server = MockServer::start().await;

    // First call returns 503, second returns 200.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(503).set_body_string("Service Unavailable"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_server)
        .await;

    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(about_json()))
        .expect(1)
        .mount(&mock_server)
        .await;

    let client = NifiClientBuilder::new(&mock_server.uri())
        .unwrap()
        .retry_policy(fast_policy())
        .build()
        .unwrap();

    let result = client.flow().get_about_info().await;
    assert!(result.is_ok(), "expected Ok after retry, got: {result:?}");
}

// -- stops after max retries ──────────────────────────────────────────────────

#[tokio::test]
async fn stops_after_max_retries() {
    let mock_server = MockServer::start().await;

    // Always returns 503. Expect 1 initial + 3 retries = 4 total calls.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(503).set_body_string("Service Unavailable"))
        .expect(4)
        .mount(&mock_server)
        .await;

    let client = NifiClientBuilder::new(&mock_server.uri())
        .unwrap()
        .retry_policy(fast_policy())
        .build()
        .unwrap();

    let err = client.flow().get_about_info().await.unwrap_err();
    assert!(
        matches!(err, NifiError::Api { status, .. } if status == 503),
        "expected Api error with status 503, got: {err:?}"
    );
}

// -- no retry without policy ──────────────────────────────────────────────────

#[tokio::test]
async fn no_retry_without_policy() {
    let mock_server = MockServer::start().await;

    // 503 with no retry policy: expect exactly 1 call.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(503).set_body_string("Service Unavailable"))
        .expect(1)
        .mount(&mock_server)
        .await;

    let client = NifiClientBuilder::new(&mock_server.uri())
        .unwrap()
        .build()
        .unwrap();

    let err = client.flow().get_about_info().await.unwrap_err();
    assert!(
        matches!(err, NifiError::Api { status, .. } if status == 503),
        "expected Api error with status 503, got: {err:?}"
    );
}

// -- does not retry non-retryable errors ──────────────────────────────────────

#[tokio::test]
async fn does_not_retry_non_retryable_errors() {
    let mock_server = MockServer::start().await;

    // 400 is not retryable: expect exactly 1 call.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(400).set_body_string("Bad Request"))
        .expect(1)
        .mount(&mock_server)
        .await;

    let client = NifiClientBuilder::new(&mock_server.uri())
        .unwrap()
        .retry_policy(fast_policy())
        .build()
        .unwrap();

    let err = client.flow().get_about_info().await.unwrap_err();
    assert!(
        matches!(err, NifiError::Api { status, .. } if status == 400),
        "expected Api error with status 400, got: {err:?}"
    );
}

// -- retry composes with auth refresh ─────────────────────────────────────────

#[tokio::test]
async fn retry_composes_with_auth_refresh() {
    let mock_server = MockServer::start().await;

    // Sequence: 503 → 401 → (login) → 200
    // Call 1: 503 (transient, triggers retry)
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(503).set_body_string("Service Unavailable"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_server)
        .await;

    // Call 2 (retry attempt 1): 401 (triggers auth refresh inside with_auth_retry)
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(401).set_body_string("Token expired"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_server)
        .await;

    // Login to refresh token
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(201).set_body_string("fresh-jwt-token"))
        .expect(1)
        .mount(&mock_server)
        .await;

    // Call 3 (auth retry of call 2): 200
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(about_json()))
        .expect(1)
        .mount(&mock_server)
        .await;

    let client = NifiClientBuilder::new(&mock_server.uri())
        .unwrap()
        .auth_provider(PasswordAuth::new("admin", "password"))
        .retry_policy(fast_policy())
        .build()
        .unwrap();

    client.set_token("expired-jwt".to_string()).await;

    let result = client.flow().get_about_info().await;
    assert!(
        result.is_ok(),
        "expected Ok after retry + auth refresh, got: {result:?}"
    );
    assert_eq!(
        client.token().await.as_deref().map(String::as_str),
        Some("fresh-jwt-token")
    );
}

// ── which failures are retried ───────────────────────────────────────────────

/// Serve `response` for `verb` on the given path and return a retrying client.
/// The server verifies on drop that exactly `calls` requests arrived.
#[allow(clippy::unwrap_used)]
async fn retrying_client(
    verb: &str,
    api_path: &str,
    response: ResponseTemplate,
    calls: u64,
) -> (MockServer, nifi_rust_client::NifiClient) {
    let server = MockServer::start().await;
    Mock::given(method(verb))
        .and(path(api_path))
        .respond_with(response)
        .expect(calls)
        .mount(&server)
        .await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .retry_policy(fast_policy())
        .build()
        .unwrap();
    client.set_token("jwt".to_string()).await;
    (server, client)
}

#[allow(clippy::unwrap_used)]
async fn create_group(client: &nifi_rust_client::NifiClient) -> NifiError {
    client
        .processgroups()
        .create_process_group("root", None, &Default::default())
        .await
        .unwrap_err()
}

const CREATE_PATH: &str = "/nifi-api/process-groups/root/process-groups";

#[tokio::test]
async fn undecodable_response_is_not_retried() {
    for (verb, api_path) in [("GET", "/nifi-api/flow/about"), ("POST", CREATE_PATH)] {
        let response = ResponseTemplate::new(200).set_body_string("<html>");
        let (_server, client) = retrying_client(verb, api_path, response, 1).await;
        let err = if verb == "GET" {
            client.flow().get_about_info().await.unwrap_err()
        } else {
            create_group(&client).await
        };
        assert!(matches!(err, NifiError::Http { .. }), "got: {err:?}");
        assert!(!err.is_retryable());
    }
}

#[tokio::test]
async fn invalid_request_is_not_retryable() {
    let (_server, client) = retrying_client("GET", "/unused", ResponseTemplate::new(200), 0).await;
    let err = client
        .provenanceevents()
        .get_input_content("1", None, Some("bad\nvalue"))
        .await
        .unwrap_err();
    assert!(matches!(err, NifiError::Http { .. }), "got: {err:?}");
    assert!(!err.is_retryable());
}

#[tokio::test]
async fn post_is_not_retried_when_it_may_have_been_processed() {
    for status in [408, 500, 502, 504] {
        let response = ResponseTemplate::new(status);
        let (_server, client) = retrying_client("POST", CREATE_PATH, response, 1).await;
        assert_eq!(create_group(&client).await.status_code(), Some(status));
    }
}

#[tokio::test]
async fn post_is_retried_when_nifi_refused_it() {
    for status in [429, 503] {
        let response = ResponseTemplate::new(status);
        let (_server, client) = retrying_client("POST", CREATE_PATH, response, 4).await;
        assert_eq!(create_group(&client).await.status_code(), Some(status));
    }
}

#[tokio::test]
async fn delete_is_still_retried_on_500() {
    let response = ResponseTemplate::new(500);
    let (_server, client) = retrying_client("DELETE", "/nifi-api/access/logout", response, 4).await;
    assert!(client.access().log_out().await.is_err());
}

#[tokio::test]
async fn post_is_not_retried_after_a_read_timeout() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(500)))
        .expect(1)
        .mount(&server)
        .await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .timeout(Duration::from_millis(50))
        .retry_policy(fast_policy())
        .build()
        .unwrap();
    client.set_token("jwt".to_string()).await;
    assert!(matches!(
        create_group(&client).await,
        NifiError::Http { .. }
    ));
}

#[tokio::test]
async fn login_outage_during_refresh_is_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(about_json()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(201).set_body_string("fresh"))
        .mount(&server)
        .await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .auth_provider(PasswordAuth::new("admin", "password"))
        .retry_policy(fast_policy())
        .build()
        .unwrap();
    client.set_token("expired".to_string()).await;
    client.flow().get_about_info().await.unwrap();
}
