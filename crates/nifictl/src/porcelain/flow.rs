//! `nifictl flow export`, `import` and `replace`.
//!
//! Dry-run previews go to stderr, because stdout carries the exported flow.

use std::io::Write;
use std::path::Path;

use nifi_rust_client::bulk;
use nifi_rust_client::dynamic::DynamicClient;
use nifi_rust_client::dynamic::types::{ProcessGroupImportEntity, RegisteredFlowSnapshot};
use nifi_rust_client::wait::{self, ProcessGroupTargetState, WaitConfig};
use serde_json::{Value, json};

use crate::dry_run::{self, CliCtx};
use crate::error::CliError;
use crate::output::CliOutput;

/// Export a process group's flow snapshot to `output` (stdout if `None`).
///
/// `--dry-run` prints the GET URL and exits with `CliOutput::Empty`.
pub async fn export(
    client: &DynamicClient,
    pg_id: &str,
    output: Option<&Path>,
    include_referenced_services: bool,
    include_component_state: bool,
    ctx: &CliCtx<'_>,
) -> Result<CliOutput, CliError> {
    if ctx.dry_run {
        let path = format!(
            "/process-groups/{}/download",
            dry_run::encode_segment(pg_id)
        );
        let mut query: Vec<(&str, String)> = Vec::new();
        if include_referenced_services {
            query.push(("includeReferencedServices", "true".to_string()));
        }
        if include_component_state {
            query.push(("includeComponentState", "true".to_string()));
        }
        let url = dry_run::format_url(ctx.base_url, &path, &query);
        preview("GET", &url, None)?;
        return Ok(CliOutput::Empty);
    }

    // Only NiFi 2.10.0+ knows this parameter, so leave it out unless asked.
    let component_state = include_component_state.then_some(true);
    let snapshot: Value = client
        .processgroups()
        .export_process_group(pg_id, Some(include_referenced_services), component_state)
        .await?;

    match output {
        None => Ok(CliOutput::Single(snapshot)),
        Some(path) => {
            let pretty = serde_json::to_string_pretty(&snapshot)
                .map_err(|e| CliError::User(format!("serialization error: {e}")))?;
            let mut file = std::fs::File::create(path)?;
            file.write_all(pretty.as_bytes())?;
            file.write_all(b"\n")?;
            Ok(CliOutput::Empty)
        }
    }
}

/// Import a snapshot file as a new child process group under `parent_pg_id`.
///
/// The new child's name is `name` if provided, else the file's stem.
/// Changes nothing that exists, so there is no confirmation prompt.
pub async fn import(
    client: &DynamicClient,
    parent_pg_id: &str,
    file: &Path,
    name: Option<&str>,
    ctx: &CliCtx<'_>,
) -> Result<CliOutput, CliError> {
    let group_name = name
        .map(str::to_string)
        .or_else(|| {
            file.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "imported".to_string());

    if ctx.dry_run {
        let path = format!(
            "/process-groups/{}/process-groups/upload",
            dry_run::encode_segment(parent_pg_id)
        );
        let url = dry_run::format_url(ctx.base_url, &path, &[]);
        // A full snapshot can be megabytes; summarise the multipart parts
        // rather than dumping the whole body.
        let summary = json!({
            "multipart": {
                "file": format!("<contents of {}>", file.display()),
                "clientId": "nifictl",
                "groupName": group_name,
                "positionX": 0.0,
                "positionY": 0.0,
            }
        });
        preview("POST", &url, Some(&summary))?;
        return Ok(CliOutput::Empty);
    }

    let data = std::fs::read(file)
        .map_err(|e| CliError::User(format!("failed to read {}: {e}", file.display())))?;
    let filename = file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("snapshot.json");

    let entity = client
        .processgroups()
        .upload_process_group(
            parent_pg_id,
            /* client_id */ "nifictl",
            /* disconnected_node_acknowledged */ None,
            /* group_name */ &group_name,
            /* position_x */ 0.0,
            /* position_y */ 0.0,
            filename,
            data,
        )
        .await?;

    CliOutput::from_entity(&entity)
}

/// Print one request of a dry run to stderr.
fn preview(method: &str, url: &str, body: Option<&Value>) -> Result<(), CliError> {
    Ok(dry_run::print(&mut std::io::stderr(), method, url, body)?)
}

/// What the confirmation prompt says `replace` will do.
pub fn replace_what(pg_id: &str) -> String {
    format!("replace contents of process group '{pg_id}'")
}

/// Overwrite a process group's contents with a snapshot file.
///
/// With `stop_first`, stop the group, wait for it to stop, replace the
/// contents and start it again. The caller has already asked for
/// confirmation.
pub async fn replace(
    client: &DynamicClient,
    pg_id: &str,
    file: &Path,
    stop_first: bool,
    wait: WaitConfig,
    ctx: &CliCtx<'_>,
) -> Result<CliOutput, CliError> {
    if ctx.dry_run {
        preview_replace(pg_id, file, stop_first, ctx)?;
        return Ok(CliOutput::Empty);
    }

    // Read the snapshot first. A bad file must not leave the group stopped.
    let snapshot = read_snapshot(file)?;
    if !stop_first {
        return replace_contents(client, pg_id, snapshot).await;
    }

    bulk::stop_process_group_dynamic(client, pg_id).await?;
    let replaced = async {
        wait::process_group_state_dynamic(client, pg_id, ProcessGroupTargetState::Stopped, wait)
            .await?;
        replace_contents(client, pg_id, snapshot).await
    }
    .await
    .inspect_err(|_| {
        eprintln!(
            "warning: the flow was not replaced and process group '{pg_id}' is still stopped; \
             start it with 'nifictl ops start-pg {pg_id}'"
        );
    })?;
    bulk::start_process_group_dynamic(client, pg_id)
        .await
        .inspect_err(|_| {
            eprintln!(
                "warning: the flow was replaced, but process group '{pg_id}' is still stopped \
                 because the restart failed"
            );
        })?;
    Ok(replaced)
}

fn read_snapshot(file: &Path) -> Result<RegisteredFlowSnapshot, CliError> {
    let content = std::fs::read_to_string(file)
        .map_err(|e| CliError::User(format!("failed to read {}: {e}", file.display())))?;
    serde_json::from_str(&content)
        .map_err(|e| CliError::User(format!("invalid snapshot JSON in {}: {e}", file.display())))
}

/// Send the snapshot, using the group's current revision.
async fn replace_contents(
    client: &DynamicClient,
    pg_id: &str,
    snapshot: RegisteredFlowSnapshot,
) -> Result<CliOutput, CliError> {
    let pg = client.processgroups().get_process_group(pg_id).await?;
    let revision = pg.revision.ok_or_else(|| {
        CliError::User(format!(
            "process group '{pg_id}' response had no revision field"
        ))
    })?;

    // The type is `#[non_exhaustive]`, so it has no struct literal here.
    let mut body = ProcessGroupImportEntity::default();
    body.disconnected_node_acknowledged = Some(false);
    body.process_group_revision = Some(revision);
    body.versioned_flow_snapshot = Some(snapshot);
    let entity = client
        .processgroups()
        .replace_process_group(pg_id, &body)
        .await?;
    CliOutput::from_entity(&entity)
}

/// Print the requests `replace` would send, in order.
fn preview_replace(
    pg_id: &str,
    file: &Path,
    stop_first: bool,
    ctx: &CliCtx<'_>,
) -> Result<(), CliError> {
    let id = dry_run::encode_segment(pg_id);
    let url = |path: String| dry_run::format_url(ctx.base_url, &path, &[]);
    let set_state = |state: &str| {
        preview(
            "PUT",
            &url(format!("/flow/process-groups/{id}")),
            Some(&json!({ "id": pg_id, "state": state })),
        )
    };

    if stop_first {
        set_state("STOPPED")?;
        eprintln!("  + would then wait for process group '{pg_id}' state=STOPPED");
    }
    // The GET shows where the revision comes from.
    preview("GET", &url(format!("/process-groups/{id}")), None)?;
    // Name the snapshot file instead of printing its content.
    preview(
        "PUT",
        &url(format!("/process-groups/{id}/flow-contents")),
        Some(&json!({
            "disconnectedNodeAcknowledged": false,
            "processGroupRevision": { "version": "<fetched from GET above>" },
            "versionedFlowSnapshot": format!("<contents of {}>", file.display()),
        })),
    )?;
    if stop_first {
        set_state("RUNNING")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{ctx, dynamic_client_on};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn export_to_stdout_returns_single_value() {
        let mock = MockServer::start().await;
        let snapshot = json!({ "flowContents": { "name": "root" } });
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-1/download"))
            .respond_with(ResponseTemplate::new(200).set_body_json(snapshot.clone()))
            .expect(1)
            .mount(&mock)
            .await;

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, false);
        let result = export(&client, "pg-1", None, false, false, &ctx)
            .await
            .unwrap();
        match result {
            CliOutput::Single(v) => assert_eq!(v, snapshot),
            _ => panic!("expected Single"),
        }
    }

    #[tokio::test]
    async fn export_to_file_writes_pretty_json() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-2/download"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "flowContents": { "name": "x" }
            })))
            .mount(&mock)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("export.json");
        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, false);
        let result = export(&client, "pg-2", Some(&out), false, false, &ctx)
            .await
            .unwrap();
        assert!(matches!(result, CliOutput::Empty));
        let body = std::fs::read_to_string(&out).unwrap();
        assert!(body.contains("\"flowContents\""));
        assert!(body.ends_with('\n'));
    }

    #[tokio::test]
    async fn export_dry_run_does_not_hit_server() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-3/download"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&mock)
            .await;
        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, true);
        let result = export(&client, "pg-3", None, false, false, &ctx)
            .await
            .unwrap();
        assert!(matches!(result, CliOutput::Empty));
    }

    #[tokio::test]
    async fn import_reads_file_and_posts_upload() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(
                "/nifi-api/process-groups/parent-1/process-groups/upload",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "new-child",
                "component": { "name": "imported" }
            })))
            .expect(1)
            .mount(&mock)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, r#"{"flowContents": {"name": "x"}}"#).unwrap();

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, false);
        let result = import(&client, "parent-1", &snap, Some("imported"), &ctx)
            .await
            .unwrap();
        match result {
            CliOutput::Single(v) => {
                assert_eq!(v.get("id").and_then(|v| v.as_str()), Some("new-child"));
            }
            _ => panic!("expected Single"),
        }
    }

    #[tokio::test]
    async fn import_dry_run_does_not_read_file_or_hit_server() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(
                "/nifi-api/process-groups/parent-2/process-groups/upload",
            ))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&mock)
            .await;

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, true);
        // A dry run must not read the file, so a missing one is fine.
        let bogus = Path::new("/no/such/snapshot.json");
        let result = import(&client, "parent-2", bogus, Some("imported"), &ctx)
            .await
            .unwrap();
        assert!(matches!(result, CliOutput::Empty));
    }

    #[tokio::test]
    async fn replace_gets_revision_then_puts_import_entity() {
        let mock = MockServer::start().await;
        // GET current revision
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-1",
                "revision": { "version": 42 },
                "component": {}
            })))
            .expect(1)
            .mount(&mock)
            .await;
        // PUT replace
        Mock::given(method("PUT"))
            .and(path("/nifi-api/process-groups/pg-1/flow-contents"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "processGroupRevision": { "version": 43 },
                "versionedFlowSnapshot": { "flowContents": {} }
            })))
            .expect(1)
            .mount(&mock)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, r#"{"flowContents": {"name": "x"}}"#).unwrap();

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, false);
        let result = replace(&client, "pg-1", &snap, false, WaitConfig::default(), &ctx)
            .await
            .unwrap();
        match result {
            CliOutput::Single(v) => {
                assert_eq!(
                    v.pointer("/processGroupRevision/version")
                        .and_then(|v| v.as_i64()),
                    Some(43)
                );
            }
            _ => panic!("expected Single"),
        }
    }

    #[tokio::test]
    async fn replace_dry_run_prints_get_and_put_without_hitting_server() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-2"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&mock)
            .await;
        Mock::given(method("PUT"))
            .and(path("/nifi-api/process-groups/pg-2/flow-contents"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&mock)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, r#"{}"#).unwrap();

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, true);
        let result = replace(&client, "pg-2", &snap, false, WaitConfig::default(), &ctx)
            .await
            .unwrap();
        assert!(matches!(result, CliOutput::Empty));
    }

    #[tokio::test]
    async fn replace_stop_first_happy_path_stops_replaces_and_starts() {
        let mock = MockServer::start().await;
        // 1. stop
        Mock::given(method("PUT"))
            .and(path("/nifi-api/flow/process-groups/pg-1"))
            .and(wiremock::matchers::body_partial_json(
                json!({ "id": "pg-1", "state": "STOPPED" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-1", "state": "STOPPED"
            })))
            .expect(1)
            .mount(&mock)
            .await;
        // 2. GET, once to see the group stopped and once for the revision
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-1",
                "revision": { "version": 7 },
                "runningCount": 0,
                "component": {}
            })))
            .expect(2)
            .mount(&mock)
            .await;
        // 3. PUT replace
        Mock::given(method("PUT"))
            .and(path("/nifi-api/process-groups/pg-1/flow-contents"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "processGroupRevision": { "version": 8 }
            })))
            .expect(1)
            .mount(&mock)
            .await;
        // 4. start
        Mock::given(method("PUT"))
            .and(path("/nifi-api/flow/process-groups/pg-1"))
            .and(wiremock::matchers::body_partial_json(
                json!({ "id": "pg-1", "state": "RUNNING" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-1", "state": "RUNNING"
            })))
            .expect(1)
            .mount(&mock)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, r#"{"flowContents": {}}"#).unwrap();

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, false);
        let result = replace(&client, "pg-1", &snap, true, WaitConfig::default(), &ctx)
            .await
            .unwrap();
        assert!(matches!(result, CliOutput::Single(_)));
    }

    #[tokio::test]
    async fn replace_stop_first_restart_failure_returns_the_original_error() {
        let mock = MockServer::start().await;
        // stop OK
        Mock::given(method("PUT"))
            .and(path("/nifi-api/flow/process-groups/pg-2"))
            .and(wiremock::matchers::body_partial_json(
                json!({ "state": "STOPPED" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-2", "state": "STOPPED"
            })))
            .expect(1)
            .mount(&mock)
            .await;
        // GET revision OK
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-2",
                "revision": { "version": 1 },
                "runningCount": 0
            })))
            .expect(2)
            .mount(&mock)
            .await;
        // PUT replace OK
        Mock::given(method("PUT"))
            .and(path("/nifi-api/process-groups/pg-2/flow-contents"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "processGroupRevision": { "version": 2 }
            })))
            .expect(1)
            .mount(&mock)
            .await;
        // start FAILS with 409
        Mock::given(method("PUT"))
            .and(path("/nifi-api/flow/process-groups/pg-2"))
            .and(wiremock::matchers::body_partial_json(
                json!({ "state": "RUNNING" }),
            ))
            .respond_with(ResponseTemplate::new(409).set_body_string("some component invalid"))
            .expect(1)
            .mount(&mock)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, r#"{"flowContents": {}}"#).unwrap();

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, false);
        let err = replace(&client, "pg-2", &snap, true, WaitConfig::default(), &ctx)
            .await
            .unwrap_err();
        match err {
            CliError::Nifi(nifi_rust_client::NifiError::Conflict { .. }) => {}
            other => panic!("expected the original error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn replace_stop_first_dry_run_does_not_hit_server() {
        let mock = MockServer::start().await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&mock)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, r#"{}"#).unwrap();

        let client = dynamic_client_on(&mock).await;
        let base_url = mock.uri();
        let ctx = ctx(&base_url, true);
        let result = replace(&client, "pg-3", &snap, true, WaitConfig::default(), &ctx)
            .await
            .unwrap();
        assert!(matches!(result, CliOutput::Empty));
    }
}
