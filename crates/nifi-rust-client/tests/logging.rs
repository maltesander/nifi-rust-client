#![cfg(not(feature = "dynamic"))]
#![allow(clippy::unwrap_used, clippy::unwrap_in_result)]
//! What the client writes to `tracing`.

use std::io::Write;
use std::sync::{Arc, Mutex};

use nifi_rust_client::NifiClientBuilder;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Capture events of the current thread until the guard is dropped.
    fn capture() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    /// Captured lines that contain `needle`.
    fn lines(&self, needle: &str) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .filter(|line| line.contains(needle))
            .map(str::to_owned)
            .collect()
    }
}

async fn server(status: u16, body: &str) -> MockServer {
    let server = MockServer::start().await;
    for verb in ["GET", "POST"] {
        Mock::given(method(verb))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&server)
            .await;
    }
    server
}

#[tokio::test]
async fn request_id_is_recorded_on_the_request_span() {
    let (log, _guard) = Log::capture();
    let server = server(200, "{}").await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .request_id_header(Some("X-Request-Id"))
        .build()
        .unwrap();
    client.set_token("jwt".to_string()).await;
    let _ = client.flow().get_about_info().await;

    let received = server.received_requests().await.unwrap();
    let id = received[0].headers["x-request-id"].to_str().unwrap();
    let lines = log.lines("NiFi API request");
    assert_eq!(lines.len(), 1, "one request event per attempt: {lines:?}");
    assert!(lines[0].contains(id), "{id} missing in: {}", lines[0]);
}

#[tokio::test]
async fn error_bodies_are_truncated_in_logs_only() {
    let (log, _guard) = Log::capture();
    let body = "x".repeat(10_000);
    let server = server(400, &body).await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .build()
        .unwrap();

    let login = client.login("admin", "pw").await.unwrap_err();
    let request = client.flow().get_about_info().await.unwrap_err();
    for err in [login, request] {
        assert!(err.to_string().contains(&body), "the error keeps the body");
    }
    assert!(!log.lines("NiFi API error").is_empty());
    assert!(log.lines("").iter().all(|line| line.len() < 1_000));
}

#[tokio::test]
async fn missing_token_is_warned_about() {
    let (log, _guard) = Log::capture();
    let server = server(401, "").await;
    let client = NifiClientBuilder::new(&server.uri())
        .unwrap()
        .build()
        .unwrap();
    let _ = client.flow().get_about_info().await;
    assert_eq!(log.lines("without a bearer token").len(), 1);
}

#[tokio::test]
async fn disabled_tls_verification_is_warned_about_once() {
    let (log, _guard) = Log::capture();
    for _ in 0..2 {
        NifiClientBuilder::new("https://nifi:8443")
            .unwrap()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap();
    }
    assert_eq!(log.lines("TLS verification disabled").len(), 1);
}
