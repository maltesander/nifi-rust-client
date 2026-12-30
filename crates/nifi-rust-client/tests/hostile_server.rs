//! The client must stay safe when a server misbehaves.
#![cfg(not(feature = "dynamic"))]
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use nifi_rust_client::config::auth::PasswordAuth;
use nifi_rust_client::wait::{self, ProcessorTargetState, WaitConfig};
use nifi_rust_client::{NifiClientBuilder, NifiError};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn login_does_not_send_the_password_to_a_redirect_target() {
    let other = MockServer::start().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(307).insert_header(
            "Location",
            format!("{}/nifi-api/access/token", other.uri()).as_str(),
        ))
        .mount(&server)
        .await;

    let client = common::client(&server);
    let error = client.login("admin", "secret").await.unwrap_err();

    assert!(other.received_requests().await.unwrap().is_empty());
    assert!(client.token().await.is_none());
    assert!(error.to_string().contains(&other.uri()), "{error}");
}

#[tokio::test]
async fn api_calls_do_not_follow_redirects() {
    let other = MockServer::start().await;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(308).insert_header("Location", other.uri().as_str()))
        .mount(&server)
        .await;

    let client = common::client_with_token(&server).await;
    let error = client.flow().get_about_info().await.unwrap_err();

    assert_eq!(error.status_code(), Some(308));
    assert!(other.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn rejected_credentials_are_tried_once_for_parallel_requests() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401).set_delay(Duration::from_millis(100)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/access/token"))
        .respond_with(ResponseTemplate::new(400).set_body_string("wrong password"))
        .expect(1)
        .mount(&server)
        .await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .auth_provider(PasswordAuth::new("admin", "old"))
        .build()
        .unwrap();
    client.set_token("expired".to_string()).await;

    let flow = client.flow();
    let results = tokio::join!(
        flow.get_about_info(),
        flow.get_about_info(),
        flow.get_about_info(),
    );

    for error in [results.0, results.1, results.2].map(Result::unwrap_err) {
        assert!(matches!(error, NifiError::Auth { .. }), "{error:?}");
    }
}

#[tokio::test]
async fn long_error_bodies_are_cut() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500).set_body_string("x".repeat(3 << 20)))
        .mount(&server)
        .await;

    let client = common::client_with_token(&server).await;
    let error = client.flow().get_about_info().await.unwrap_err();

    let NifiError::Api { message, .. } = error else {
        panic!("{error:?}");
    };
    assert_eq!(message.len(), 1 << 20);
}

#[tokio::test]
async fn wait_timeout_ends_a_request_that_hangs() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(30)))
        .mount(&server)
        .await;
    let client = common::client_with_token(&server).await;

    let start = Instant::now();
    let error = wait::processor_state(
        &client,
        "p",
        ProcessorTargetState::Running,
        WaitConfig {
            timeout: Duration::from_millis(200),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();

    assert!(matches!(error, NifiError::Timeout { .. }), "{error:?}");
    assert!(start.elapsed() < Duration::from_secs(10));
}
