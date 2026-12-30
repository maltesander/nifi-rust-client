//! End-to-end behaviour of the `nifictl` binary against a mock NiFi.

#![allow(clippy::unwrap_used)]

mod common;

use std::process::{Command, Output};

use common::nifictl;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn about() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "about": { "title": "NiFi", "version": "2.13.0" }
    }))
}

/// A mock NiFi that answers the version probe for any caller.
async fn nifi() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(about())
        .mount(&server)
        .await;
    server
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_ok(output: &Output) {
    assert!(output.status.success(), "stderr: {}", stderr(output));
}

/// `nifictl --url <server> --token t <args>`
fn with_token(server: &MockServer, args: &[&str]) -> Command {
    let mut cmd = nifictl();
    cmd.args(["--url", &server.uri(), "--token", "t"])
        .args(args);
    cmd
}

// ── Responses that are not a named JSON type ───────────────────────────────

#[tokio::test]
async fn text_response_is_printed_without_json_quotes() {
    let server = nifi().await;
    Mock::given(path("/nifi-api/flow/client-id"))
        .respond_with(ResponseTemplate::new(200).set_body_string("client-42"))
        .mount(&server)
        .await;
    let output = with_token(&server, &["flow", "generate-client-id"])
        .output()
        .unwrap();
    assert_ok(&output);
    assert_eq!(stdout(&output), "client-42\n");
}

#[tokio::test]
async fn binary_response_reaches_stdout_unmodified() {
    let bytes: Vec<u8> = vec![0, 159, 146, 150, b'"', b'\r', 255];
    let server = nifi().await;
    Mock::given(path("/nifi-api/flowfile-queues/q/flowfiles/ff/content"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&server)
        .await;
    let output = with_token(
        &server,
        &["flow-file-queues", "download-flow-file-content", "q", "ff"],
    )
    .output()
    .unwrap();
    assert_ok(&output);
    assert_eq!(output.stdout, bytes);
}

#[tokio::test]
async fn inline_json_response_is_printed() {
    let server = nifi().await;
    let snapshot = json!({ "flowContents": { "name": "x" } });
    Mock::given(path("/nifi-api/process-groups/pg/download"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&snapshot))
        .mount(&server)
        .await;
    let output = with_token(&server, &["process-groups", "export-process-group", "pg"])
        .output()
        .unwrap();
    assert_ok(&output);
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(printed, snapshot);
}

#[tokio::test]
#[ignore = "nifi-rust-client sends GET instead of POST for this endpoint"]
async fn text_response_of_a_post_is_printed() {
    let server = nifi().await;
    Mock::given(method("POST"))
        .and(path("/nifi-api/versions/active-requests"))
        .respond_with(ResponseTemplate::new(200).set_body_string("req-1"))
        .mount(&server)
        .await;
    let output = with_token(
        &server,
        &[
            "versions",
            "create-version-control-request",
            "--body",
            r#"{"processGroupId":"pg"}"#,
        ],
    )
    .output()
    .unwrap();
    assert_ok(&output);
    assert_eq!(stdout(&output), "req-1\n");
}

// ── --dry-run ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn dry_run_of_a_get_sends_nothing() {
    let server = nifi().await;
    let output = nifictl()
        .args(["--url", &server.uri(), "--dry-run"])
        .args(["flow", "search-cluster", "--q", "abc"])
        .output()
        .unwrap();
    assert_ok(&output);
    let expected = format!(
        "GET {}/nifi-api/flow/cluster/search-results?q=abc",
        server.uri()
    );
    assert!(stdout(&output).contains(&expected), "{}", stdout(&output));
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

#[test]
fn dry_run_shows_percent_encoded_paths() {
    let run = |args: &[&str]| {
        let output = nifictl()
            .args(["--url", "http://n", "--dry-run"])
            .args(args)
            .output()
            .unwrap();
        assert_ok(&output);
        stdout(&output) + &stderr(&output)
    };
    assert!(run(&["funnels", "remove-funnel", "a/b c"]).contains("/funnels/a%2Fb%20c"));
    assert!(run(&["ops", "stop-pg", "a/b"]).contains("/process-groups/a%2Fb"));
    assert!(run(&["flow", "export", "a/b"]).contains("/process-groups/a%2Fb/download"));
    // The policy resource is itself a path, so its slashes stay.
    let policy = ["policies", "get-access-policy-for-resource", "read"];
    assert!(
        run(&[&policy[..], &["process-groups/ro ot"]].concat())
            .contains("/policies/read/process-groups/ro%20ot")
    );
}
