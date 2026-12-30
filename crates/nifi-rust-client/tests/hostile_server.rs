//! The client must stay safe when a server misbehaves.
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

/// A server that sends `head` and then endless data until the client hangs up.
async fn endless_server(head: &'static str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = [0; 4096];
            let _ = socket.read(&mut request).await;
            let _ = socket.write_all(head.as_bytes()).await;
            while socket.write_all(&[b' '; 4096]).await.is_ok() {}
        }
    });
    url
}

#[tokio::test]
async fn json_and_text_responses_are_limited() {
    for head in [
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 99999999999\r\n\r\n",
    ] {
        let url = endless_server(head).await;
        let client = NifiClientBuilder::new(&url)
            .unwrap()
            .max_response_size(100_000)
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let flow = client.flow();
        for error in [
            flow.get_about_info().await.unwrap_err(),
            flow.generate_client_id().await.unwrap_err(),
        ] {
            assert!(
                matches!(error, NifiError::ResponseTooLarge { limit: 100_000 }),
                "{error:?}"
            );
            assert!(!error.is_retryable());
        }
    }
}

#[tokio::test]
async fn a_response_of_exactly_the_limit_is_accepted() {
    let server = MockServer::start().await;
    let body = r#"{"about":{"version":"2.9.0"}}"#;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .mount(&server)
        .await;
    for (limit, fits) in [(body.len(), true), (body.len() - 1, false)] {
        let client = NifiClientBuilder::new(&server.uri())
            .unwrap()
            .max_response_size(limit as u64)
            .build()
            .unwrap();
        assert_eq!(client.flow().get_about_info().await.is_ok(), fits);
    }
}

#[tokio::test]
async fn invalid_json_error_names_the_url() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>"))
        .mount(&server)
        .await;
    let error = common::client(&server)
        .flow()
        .get_about_info()
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("/nifi-api/flow/about"),
        "{error}"
    );
}
