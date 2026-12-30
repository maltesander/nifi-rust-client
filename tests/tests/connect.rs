//! Integration tests require a running NiFi instance.
//! Use tests/run.sh to start one, or set env vars manually:
//!   NIFI_URL          (default: https://localhost:8443)
//!   NIFI_USERNAME     (default: admin)
//!   NIFI_PASSWORD     (default: adminpassword123)
//!   NIFI_CA_CERT_PATH (optional: path to PEM CA cert for TLS verification)

mod helpers;

use helpers::{nifi_password, nifi_url, nifi_username};

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn login_and_connect_insecure() {
    let client = nifi_rust_client::NifiClientBuilder::new(&nifi_url())
        .expect("failed to parse NiFi URL")
        .danger_accept_invalid_certs(true)
        .build()
        .expect("failed to build NiFi client");

    client
        .login(&nifi_username(), &nifi_password())
        .await
        .expect("failed to log in to NiFi");

    client
        .flow()
        .get_about_info()
        .await
        .expect("failed to reach NiFi");
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn login_and_connect_with_ca_cert() {
    let cert_path = match std::env::var("NIFI_CA_CERT_PATH") {
        Ok(p) => p,
        Err(_) => {
            println!("NIFI_CA_CERT_PATH not set, skipping CA cert test");
            return;
        }
    };

    let ca_cert = std::fs::read(&cert_path)
        .unwrap_or_else(|e| panic!("failed to read CA cert from {cert_path}: {e}"));

    let client = nifi_rust_client::NifiClientBuilder::new(&nifi_url())
        .expect("failed to parse NiFi URL")
        .add_root_certificate(&ca_cert)
        .build()
        .expect("failed to build NiFi client with CA cert");

    client
        .login(&nifi_username(), &nifi_password())
        .await
        .expect("failed to log in to NiFi");

    client
        .flow()
        .get_about_info()
        .await
        .expect("failed to reach NiFi");
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn server_version_is_a_2_x_version() {
    let client = helpers::logged_in_client().await;
    let version = client.server_version().await.expect("no server version");
    assert_eq!(version.major, 2, "{version}");
}

/// The test server is a single node.
#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn standalone_server_has_no_cluster_node_id() {
    let client = helpers::logged_in_client().await;
    let node = client.cluster_node_id().await.expect("request failed");
    assert_eq!(node, None);
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn about_returns_info() {
    let client = helpers::logged_in_client().await;
    let about = client
        .flow()
        .get_about_info()
        .await
        .expect("failed to get about");
    assert!(about.title.is_some());
    assert!(about.version.is_some());
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn resources_returns_ok() {
    let client = helpers::logged_in_client().await;
    client
        .resources()
        .get_resources()
        .await
        .expect("failed to get resources");
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn system_diagnostics_returns_ok() {
    let client = helpers::logged_in_client().await;
    client
        .systemdiagnostics()
        .get_system_diagnostics(None, None, None)
        .await
        .expect("failed to get system diagnostics");
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn current_user_returns_identity() {
    let client = helpers::logged_in_client().await;
    let user = client
        .flow()
        .get_current_user()
        .await
        .expect("failed to get current user");
    assert!(user.identity.is_some());
}

#[tokio::test]
#[ignore = "requires a running NiFi instance (use tests/run.sh)"]
async fn get_process_group_root() {
    let client = helpers::logged_in_client().await;
    let pg = client
        .processgroups()
        .get_process_group("root")
        .await
        .expect("failed to get root process group");
    assert!(pg.id.is_some());
}
