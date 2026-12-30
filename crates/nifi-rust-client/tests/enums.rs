#![allow(clippy::unwrap_used)]
//! Enums of the generated types keep values that the client does not know.

mod common;

use nifi_rust_client::types::{
    ControllerServiceDtoState, ControllerServiceEntity, DiagnosticLevel,
};
use serde_json::json;
use wiremock::matchers::{body_partial_json, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[test]
fn known_values_convert_both_ways() {
    let state = ControllerServiceDtoState::from("ENABLED");
    assert_eq!(state, ControllerServiceDtoState::Enabled);
    assert_eq!(state.as_str(), "ENABLED");
    assert_eq!(state.to_string(), "ENABLED");
    assert_eq!(String::from(state), "ENABLED");
    assert_eq!(DiagnosticLevel::Verbose.to_string(), "VERBOSE");
}

/// A newer NiFi may add a state. Reading a service and sending it back must not
/// change it.
#[tokio::test]
async fn unknown_enum_value_round_trips() {
    let server = MockServer::start().await;
    let service = json!({ "id": "s", "component": { "id": "s", "state": "HIBERNATING" } });
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&service))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(body_partial_json(&service))
        .respond_with(ResponseTemplate::new(200).set_body_json(&service))
        .expect(1)
        .mount(&server)
        .await;
    let client = common::client_with_token(&server).await;

    let read: ControllerServiceEntity = client
        .controller_services()
        .get_controller_service("s", None)
        .await
        .unwrap();
    assert_eq!(
        read.component.as_ref().unwrap().state,
        Some(ControllerServiceDtoState::Unknown("HIBERNATING".into()))
    );
    client
        .controller_services()
        .update_controller_service("s", &read)
        .await
        .unwrap();
}
