// Shared helpers for integration tests.
// This file is auto-discovered by Cargo as a test binary with no tests of its own;
// functions here are used via `mod helpers;` in sibling test files.
#![allow(dead_code)]

use nifi_rust_client::{
    NifiClient, NifiClientBuilder,
    types::{
        ConnectableDto, ConnectableDtoType, ConnectionDto, ConnectionEntity,
        ConnectionEntityDestinationType, ConnectionEntitySourceType, PositionDto, ProcessGroupDto,
        ProcessGroupEntity, ProcessorConfigDto, ProcessorDto, ProcessorDtoState, ProcessorEntity,
        ProcessorRunStatusEntity, ProcessorRunStatusEntityState, ProvenanceDto, ProvenanceEntity,
        ProvenanceEventDto, ProvenanceRequestDto, RevisionDto,
    },
};

pub fn nifi_url() -> String {
    std::env::var("NIFI_URL").unwrap_or_else(|_| "https://localhost:8443".to_string())
}

pub fn nifi_username() -> String {
    std::env::var("NIFI_USERNAME").unwrap_or_else(|_| "admin".to_string())
}

pub fn nifi_password() -> String {
    std::env::var("NIFI_PASSWORD").unwrap_or_else(|_| "adminpassword123".to_string())
}

/// Held while a test gets its token. NiFi limits the logins per second, so on a
/// fresh server only the first test may log in and the others reuse its token.
static TOKEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn logged_in_client() -> NifiClient {
    let _guard = TOKEN.lock().await;
    let client = NifiClientBuilder::new(&nifi_url())
        .expect("failed to parse NiFi URL")
        .danger_accept_invalid_certs(true)
        .build()
        .expect("failed to build NiFi client");

    // The file also covers the test binaries that run after this one.
    // Token path: /tmp/nifi_test_token_<url_hash>
    let token_path = {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut h = DefaultHasher::new();
        nifi_url().hash(&mut h);
        std::path::PathBuf::from(format!("/tmp/nifi_test_token_{:x}", h.finish()))
    };

    // Try reading a cached token first.
    if let Ok(token) = std::fs::read_to_string(&token_path) {
        let token = token.trim().to_string();
        if !token.is_empty() {
            client.set_token(token).await;
            // Quick sanity-check: if the token is still valid, use it.
            if client.flow().get_about_info().await.is_ok() {
                return client;
            }
            // Token expired, fall through to re-login below.
        }
    }

    client
        .login(&nifi_username(), &nifi_password())
        .await
        .expect("failed to log in");

    // Cache the fresh token for sibling tests in this run.
    if let Some(token) = client.token().await {
        let _ = std::fs::write(&token_path, token);
    }

    client
}

/// Create a throwaway process group under root for use as a test parent.
/// Returns `(id, revision_version)`.
pub async fn create_temp_process_group(client: &NifiClient, name: &str) -> (String, i64) {
    let body = ProcessGroupEntity {
        component: Some(ProcessGroupDto {
            name: Some(name.to_string()),
            position: Some(PositionDto {
                x: Some(0.0),
                y: Some(0.0),
            }),
            ..Default::default()
        }),
        revision: Some(RevisionDto {
            version: Some(0),
            ..Default::default()
        }),
        ..Default::default()
    };
    let created = client
        .processgroups()
        .create_process_group("root", None, &body)
        .await
        .expect("failed to create temp process group");
    let id = created.id.clone().expect("created PG has no id");
    let version = created
        .revision
        .as_ref()
        .and_then(|r| r.version)
        .expect("created PG has no revision version");
    (id, version)
}

pub async fn delete_temp_process_group(client: &NifiClient, id: &str, version: i64) {
    client
        .processgroups()
        .remove_process_group(id, Some(&version.to_string()), None, None)
        .await
        .expect("failed to delete temp process group");
}

pub fn revision(version: i64) -> RevisionDto {
    RevisionDto {
        version: Some(version),
        ..Default::default()
    }
}

/// Start a processor and return the new revision version.
pub async fn start_processor(client: &NifiClient, proc_id: &str, version: i64) -> i64 {
    let result = client
        .processors()
        .update_run_status(
            proc_id,
            &ProcessorRunStatusEntity {
                state: Some(ProcessorRunStatusEntityState::Running),
                revision: Some(revision(version)),
                ..Default::default()
            },
        )
        .await
        .expect("failed to start processor");
    result
        .revision
        .as_ref()
        .and_then(|r| r.version)
        .expect("started entity has no revision version")
}

/// Stop a processor and return the new revision version.
pub async fn stop_processor(client: &NifiClient, proc_id: &str, version: i64) -> i64 {
    let result = client
        .processors()
        .update_run_status(
            proc_id,
            &ProcessorRunStatusEntity {
                state: Some(ProcessorRunStatusEntityState::Stopped),
                revision: Some(revision(version)),
                ..Default::default()
            },
        )
        .await
        .expect("failed to stop processor");
    result
        .revision
        .as_ref()
        .and_then(|r| r.version)
        .expect("stopped entity has no revision version")
}

/// Whether the server runs the given NiFi version, as major and minor, or a newer one.
pub async fn server_is_at_least(client: &NifiClient, version: (u64, u64)) -> bool {
    let server = client
        .server_version()
        .await
        .expect("failed to read the server version");
    (server.major, server.minor) >= version
}

// ── Test flow setup ─────────────────────────────────────────────────────────
//
// A minimal GenerateFlowFile → LogAttribute flow used by field-presence tests.
// The flow is created once per test binary via `OnceCell` and left running.
// Each call to `ensure_test_flow` verifies the processors are still running.

pub const TEST_FLOW_PG_NAME: &str = "nifi_rust_client_test__field_presence";
pub const TEST_FLOW_GFF_NAME: &str = "nifi_rust_client_test__generate_flow_file";
pub const TEST_FLOW_LA_NAME: &str = "nifi_rust_client_test__log_attribute";

pub struct TestFlowIds {
    pub pg_id: String,
    pub gff_id: String,
    pub la_id: String,
    pub gff_revision: i64,
    pub la_revision: i64,
}

static TEST_FLOW: tokio::sync::OnceCell<TestFlowIds> = tokio::sync::OnceCell::const_new();

/// Ensures the test flow exists and is running. Creates it on first call;
/// verifies processors are running on every call.
pub async fn ensure_test_flow(client: &NifiClient) -> &'static TestFlowIds {
    let ids = TEST_FLOW
        .get_or_init(|| async {
            // ── Find or create the dedicated child PG ───────────────────────
            // Processors live in a child PG (not root) so that the cascading
            // /data/process-groups/{root} policy grants provenance visibility
            // on all NiFi versions.
            let flow = client
                .flow()
                .get_flow("root", None)
                .await
                .expect("failed to get root flow");

            let child_pgs = flow
                .process_group_flow
                .as_ref()
                .and_then(|pgf| pgf.flow.as_ref())
                .and_then(|f| f.process_groups.as_ref())
                .cloned()
                .unwrap_or_default();

            let existing_pg = child_pgs.iter().find(|pg| {
                pg.component.as_ref().and_then(|c| c.name.as_deref()) == Some(TEST_FLOW_PG_NAME)
            });

            let pg_id = if let Some(pg) = existing_pg {
                pg.id.clone().expect("test PG has no id")
            } else {
                create_temp_process_group(client, TEST_FLOW_PG_NAME).await.0
            };

            // ── Find or create processors inside the child PG ───────────────
            let pg_flow = client
                .flow()
                .get_flow(&pg_id, None)
                .await
                .expect("failed to get test PG flow");
            let processors = pg_flow
                .process_group_flow
                .as_ref()
                .and_then(|pgf| pgf.flow.as_ref())
                .and_then(|f| f.processors.as_ref())
                .cloned()
                .unwrap_or_default();

            let existing_gff = processors.iter().find(|p| {
                p.component.as_ref().and_then(|c| c.name.as_deref()) == Some(TEST_FLOW_GFF_NAME)
            });
            let existing_la = processors.iter().find(|p| {
                p.component.as_ref().and_then(|c| c.name.as_deref()) == Some(TEST_FLOW_LA_NAME)
            });

            let (gff_id, gff_rev) = if let Some(p) = existing_gff {
                (
                    p.id.clone().expect("GFF processor has no id"),
                    p.revision.as_ref().and_then(|r| r.version).unwrap_or(0),
                )
            } else {
                let body = make_processor_entity(
                    TEST_FLOW_GFF_NAME,
                    "org.apache.nifi.processors.standard.GenerateFlowFile",
                    100.0,
                    100.0,
                    Some("5 sec"),
                    None,
                );
                let created = client
                    .processgroups()
                    .create_processor(&pg_id, &body)
                    .await
                    .expect("failed to create GFF processor");
                (
                    created.id.clone().expect("created GFF has no id"),
                    created
                        .revision
                        .as_ref()
                        .and_then(|r| r.version)
                        .unwrap_or(0),
                )
            };

            let (la_id, la_rev) = if let Some(p) = existing_la {
                (
                    p.id.clone().expect("LA processor has no id"),
                    p.revision.as_ref().and_then(|r| r.version).unwrap_or(0),
                )
            } else {
                let body = make_processor_entity(
                    TEST_FLOW_LA_NAME,
                    "org.apache.nifi.processors.standard.LogAttribute",
                    500.0,
                    100.0,
                    None,
                    Some(vec!["success".to_string()]),
                );
                let created = client
                    .processgroups()
                    .create_processor(&pg_id, &body)
                    .await
                    .expect("failed to create LA processor");
                (
                    created.id.clone().expect("created LA has no id"),
                    created
                        .revision
                        .as_ref()
                        .and_then(|r| r.version)
                        .unwrap_or(0),
                )
            };

            // ── Find or create connection GFF → LA ──────────────────────────
            let connections = pg_flow
                .process_group_flow
                .as_ref()
                .and_then(|pgf| pgf.flow.as_ref())
                .and_then(|f| f.connections.as_ref())
                .cloned()
                .unwrap_or_default();

            let conn_exists = connections.iter().any(|c| {
                c.component
                    .as_ref()
                    .map(|cd| {
                        cd.source.as_ref().map(|s| s.id.as_str()) == Some(&gff_id)
                            && cd.destination.as_ref().map(|d| d.id.as_str()) == Some(&la_id)
                    })
                    .unwrap_or(false)
            });

            if !conn_exists {
                let conn_body = make_connection_entity(&gff_id, &la_id, &pg_id);
                client
                    .processgroups()
                    .create_connection(&pg_id, &conn_body)
                    .await
                    .expect("failed to create GFF→LA connection");
            }

            // ── Start processors if not running ─────────────────────────────
            for (proc_id, rev) in [(&gff_id, gff_rev), (&la_id, la_rev)] {
                start_if_not_running(client, proc_id, rev).await;
            }

            TestFlowIds {
                pg_id,
                gff_id,
                la_id,
                gff_revision: gff_rev,
                la_revision: la_rev,
            }
        })
        .await;

    // ── Per-call verify: ensure processors are still running ─────────────
    verify_test_flow_running(client, ids).await;
    ids
}

/// Quick check that the test flow processors are running; restarts if stopped.
async fn verify_test_flow_running(client: &NifiClient, ids: &TestFlowIds) {
    for proc_id in [&ids.gff_id, &ids.la_id] {
        start_if_not_running(client, proc_id, 0).await;
    }
}

/// Fetches a processor's state and starts it if not running.
async fn start_if_not_running(client: &NifiClient, proc_id: &str, fallback_rev: i64) {
    let proc = client
        .processors()
        .get_processor(proc_id)
        .await
        .expect("failed to get processor");
    let state = proc.component.as_ref().and_then(|c| c.state.as_ref());
    if state != Some(&ProcessorDtoState::Running) {
        let version = proc.revision.as_ref().and_then(|r| r.version);
        start_processor(client, proc_id, version.unwrap_or(fallback_rev)).await;
    }
}

fn make_processor_entity(
    name: &str,
    processor_type: &str,
    x: f64,
    y: f64,
    scheduling_period: Option<&str>,
    auto_terminate: Option<Vec<String>>,
) -> ProcessorEntity {
    ProcessorEntity {
        component: Some(ProcessorDto {
            name: Some(name.to_string()),
            r#type: Some(processor_type.to_string()),
            position: Some(PositionDto {
                x: Some(x),
                y: Some(y),
            }),
            config: Some(ProcessorConfigDto {
                scheduling_period: scheduling_period.map(str::to_string),
                auto_terminated_relationships: auto_terminate,
                ..Default::default()
            }),
            ..Default::default()
        }),
        revision: Some(revision(0)),
        ..Default::default()
    }
}

/// A connection for the `success` relationship between two processors.
fn make_connection_entity(source_id: &str, dest_id: &str, group_id: &str) -> ConnectionEntity {
    let end = |id: &str| ConnectableDto {
        id: id.to_string(),
        group_id: group_id.to_string(),
        r#type: ConnectableDtoType::Processor,
        ..Default::default()
    };
    ConnectionEntity {
        source_type: ConnectionEntitySourceType::Processor,
        destination_type: ConnectionEntityDestinationType::Processor,
        component: Some(ConnectionDto {
            source: Some(end(source_id)),
            destination: Some(end(dest_id)),
            selected_relationships: Some(vec!["success".to_string()]),
            ..Default::default()
        }),
        revision: Some(revision(0)),
        ..Default::default()
    }
}

/// Returns a `ProcessorEntity` from the test flow (the GenerateFlowFile processor).
pub async fn get_test_processor_entity(client: &NifiClient) -> ProcessorEntity {
    let ids = ensure_test_flow(client).await;
    client
        .processors()
        .get_processor(&ids.gff_id)
        .await
        .expect("failed to get test processor entity")
}

/// Returns a `ProvenanceEventDto` from the test flow. Submits a provenance query,
/// polls until finished, and retries up to 10 times (with 2s sleeps) to allow
/// the GenerateFlowFile processor to produce events.
#[allow(clippy::panic)]
pub async fn get_test_provenance_event(client: &NifiClient) -> ProvenanceEventDto {
    let _ids = ensure_test_flow(client).await;

    // Give the flow time to generate events.
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;

    for attempt in 0..10 {
        let query_body = ProvenanceEntity {
            provenance: Some(ProvenanceDto {
                request: Some(ProvenanceRequestDto {
                    max_results: Some(10),
                    incremental_results: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        };
        let submitted = client
            .provenance()
            .submit_provenance_request(&query_body)
            .await
            .expect("failed to submit provenance query");
        let query_id = submitted.id.clone().expect("provenance query has no id");

        // Waits until the query is finished, then deletes it.
        let provenance = nifi_rust_client::wait::provenance_query(
            client,
            &query_id,
            nifi_rust_client::wait::WaitConfig::default(),
        )
        .await
        .expect("provenance query did not finish");

        if let Some(event) = provenance
            .results
            .and_then(|r| r.provenance_events)
            .and_then(|mut events| {
                if events.is_empty() {
                    None
                } else {
                    Some(events.remove(0))
                }
            })
        {
            return event;
        }

        if attempt < 9 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }

    panic!("no provenance events found after 10 attempts, is the test flow running?");
}
