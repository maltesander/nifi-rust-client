#![cfg(not(feature = "dynamic"))]

mod common;

use futures_util::StreamExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn client_is_usable_after_dropping_a_stream_mid_body() {
    let mock_server = MockServer::start().await;

    // Serve a 1 MiB body so chunked streaming is possible.
    let body = vec![0u8; 1 << 20];
    Mock::given(method("GET"))
        .and(path("/nifi-api/provenance-events/42/content/input"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(body)
                .insert_header("Content-Type", "application/octet-stream"),
        )
        .expect(1)
        .mount(&mock_server)
        .await;

    // Follow-up request to verify the client still works.
    Mock::given(method("GET"))
        .and(path("/nifi-api/flow/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::about_json()))
        .expect(1)
        .mount(&mock_server)
        .await;

    let client = common::client_with_token(&mock_server).await;

    let mut stream = client
        .provenanceevents()
        .get_input_content_stream("42", None, None)
        .await
        .expect("get input content stream");

    // Consume at least one chunk, then drop.
    let first_chunk = stream.next().await;
    assert!(first_chunk.is_some(), "expected at least one chunk");
    drop(stream);

    // Follow-up request must succeed, the canceled download must not break the connection pool.
    let about = client.flow().get_about_info().await.unwrap();
    assert_eq!(about.version.as_deref(), Some("2.9.0"));
}
