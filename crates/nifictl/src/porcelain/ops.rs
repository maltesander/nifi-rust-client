//! `nifictl ops`: bulk state changes on a process group.

use nifi_rust_client::bulk;
use nifi_rust_client::dynamic::DynamicClient;
use nifi_rust_client::wait::{
    self, ControllerServiceTargetState, ProcessGroupTargetState, WaitConfig,
};
use serde_json::json;

use crate::cli::OpsCommand;
use crate::dry_run::{self, CliCtx};
use crate::error::CliError;
use crate::output::CliOutput;

/// The process group a command acts on, and the state it requests.
fn target(cmd: &OpsCommand) -> (&str, &'static str) {
    match cmd {
        OpsCommand::StartPg { pg_id } => (pg_id, "RUNNING"),
        OpsCommand::StopPg { pg_id } => (pg_id, "STOPPED"),
        OpsCommand::EnableServices { pg_id } => (pg_id, "ENABLED"),
        OpsCommand::DisableServices { pg_id } => (pg_id, "DISABLED"),
    }
}

/// What the confirmation prompt says the command will do. `None` for
/// commands that need no confirmation.
pub fn confirmation(cmd: &OpsCommand) -> Option<String> {
    match cmd {
        OpsCommand::StopPg { pg_id } => {
            Some(format!("stop all processors in process group '{pg_id}'"))
        }
        OpsCommand::DisableServices { pg_id } => Some(format!(
            "disable all controller services in process group '{pg_id}'"
        )),
        OpsCommand::StartPg { .. } | OpsCommand::EnableServices { .. } => None,
    }
}

/// What `--wait` waits for, as shown by `--dry-run`.
pub fn describe_wait(cmd: &OpsCommand) -> String {
    let (pg_id, state) = target(cmd);
    match cmd {
        OpsCommand::StartPg { .. } | OpsCommand::StopPg { .. } => {
            format!("wait for process group '{pg_id}' state={state}")
        }
        OpsCommand::EnableServices { .. } | OpsCommand::DisableServices { .. } => {
            format!("wait for controller services in process group '{pg_id}' state={state}")
        }
    }
}

/// Send the state change. The caller has already asked for confirmation.
pub async fn run(
    client: &DynamicClient,
    cmd: &OpsCommand,
    ctx: &CliCtx<'_>,
) -> Result<CliOutput, CliError> {
    if ctx.dry_run {
        let (pg_id, state) = target(cmd);
        let mut path = format!("/flow/process-groups/{}", dry_run::encode_segment(pg_id));
        if matches!(
            cmd,
            OpsCommand::EnableServices { .. } | OpsCommand::DisableServices { .. }
        ) {
            path.push_str("/controller-services");
        }
        let url = dry_run::format_url(ctx.base_url, &path, &[]);
        let body = json!({ "id": pg_id, "state": state });
        dry_run::print(&mut std::io::stdout(), "PUT", &url, Some(&body))?;
        return Ok(CliOutput::Empty);
    }
    match cmd {
        OpsCommand::StartPg { pg_id } => {
            CliOutput::from_entity(&bulk::start_process_group_dynamic(client, pg_id).await?)
        }
        OpsCommand::StopPg { pg_id } => {
            CliOutput::from_entity(&bulk::stop_process_group_dynamic(client, pg_id).await?)
        }
        OpsCommand::EnableServices { pg_id } => CliOutput::from_entity(
            &bulk::enable_all_controller_services_dynamic(client, pg_id).await?,
        ),
        OpsCommand::DisableServices { pg_id } => CliOutput::from_entity(
            &bulk::disable_all_controller_services_dynamic(client, pg_id).await?,
        ),
    }
}

/// Poll until the state requested by `cmd` is reached.
pub async fn wait_for_ops(
    client: &DynamicClient,
    cmd: &OpsCommand,
    config: WaitConfig,
) -> Result<(), CliError> {
    use ControllerServiceTargetState::{Disabled, Enabled};
    use ProcessGroupTargetState::{Running, Stopped};

    let group =
        |pg_id, state| wait::process_group_state_dynamic(client, pg_id, state, config.clone());
    let services = |pg_id, state| {
        wait::process_group_controller_services_state_dynamic(client, pg_id, state, config.clone())
    };
    match cmd {
        OpsCommand::StartPg { pg_id } => drop(group(pg_id, Running).await?),
        OpsCommand::StopPg { pg_id } => drop(group(pg_id, Stopped).await?),
        OpsCommand::EnableServices { pg_id } => drop(services(pg_id, Enabled).await?),
        OpsCommand::DisableServices { pg_id } => drop(services(pg_id, Disabled).await?),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::test_support::{ctx, dynamic_client_on};
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fast_config(timeout_ms: u64) -> WaitConfig {
        WaitConfig {
            timeout: Duration::from_millis(timeout_ms),
            poll_interval: Duration::from_millis(10),
            ..Default::default()
        }
    }

    fn all_commands() -> [(OpsCommand, &'static str); 4] {
        let pg_id = || "pg-1".to_string();
        let group = "/nifi-api/flow/process-groups/pg-1";
        let services = "/nifi-api/flow/process-groups/pg-1/controller-services";
        [
            (OpsCommand::StartPg { pg_id: pg_id() }, group),
            (OpsCommand::StopPg { pg_id: pg_id() }, group),
            (OpsCommand::EnableServices { pg_id: pg_id() }, services),
            (OpsCommand::DisableServices { pg_id: pg_id() }, services),
        ]
    }

    #[tokio::test]
    async fn each_command_requests_its_state() {
        for ((cmd, url_path), state) in all_commands()
            .into_iter()
            .zip(["RUNNING", "STOPPED", "ENABLED", "DISABLED"])
        {
            let mock = MockServer::start().await;
            let body = json!({ "id": "pg-1", "state": state });
            Mock::given(method("PUT"))
                .and(path(url_path))
                .and(body_partial_json(&body))
                .respond_with(ResponseTemplate::new(200).set_body_json(&body))
                .expect(1)
                .mount(&mock)
                .await;
            let client = dynamic_client_on(&mock).await;
            match run(&client, &cmd, &ctx(&mock.uri(), false)).await.unwrap() {
                CliOutput::Single(v) => assert_eq!(v["state"], state),
                other => panic!("expected Single, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn dry_run_does_not_hit_the_server() {
        let mock = MockServer::start().await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&mock)
            .await;
        let client = dynamic_client_on(&mock).await;
        for (cmd, _) in all_commands() {
            let result = run(&client, &cmd, &ctx(&mock.uri(), true)).await.unwrap();
            assert!(matches!(result, CliOutput::Empty));
        }
    }

    #[test]
    fn only_stop_and_disable_need_confirmation() {
        let needs: Vec<bool> = all_commands()
            .iter()
            .map(|(cmd, _)| confirmation(cmd).is_some())
            .collect();
        assert_eq!(needs, [false, true, false, true]);
    }

    #[tokio::test]
    async fn wait_resolves_when_the_group_is_running() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-1", "runningCount": 2, "stoppedCount": 0
            })))
            .mount(&mock)
            .await;
        let client = dynamic_client_on(&mock).await;
        let cmd = OpsCommand::StartPg {
            pg_id: "pg-1".to_string(),
        };
        wait_for_ops(&client, &cmd, fast_config(1000))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn wait_resolves_when_services_are_disabled() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(
                "/nifi-api/flow/process-groups/pg-2/controller-services",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "controllerServices": [
                    { "component": { "state": "DISABLED", "validationStatus": "VALID" } }
                ]
            })))
            .mount(&mock)
            .await;
        let client = dynamic_client_on(&mock).await;
        let cmd = OpsCommand::DisableServices {
            pg_id: "pg-2".to_string(),
        };
        wait_for_ops(&client, &cmd, fast_config(1000))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn wait_times_out_when_the_state_is_never_reached() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/nifi-api/process-groups/pg-9"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pg-9", "runningCount": 1, "stoppedCount": 3
            })))
            .mount(&mock)
            .await;
        let client = dynamic_client_on(&mock).await;
        let cmd = OpsCommand::StartPg {
            pg_id: "pg-9".to_string(),
        };
        let err = wait_for_ops(&client, &cmd, fast_config(50))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            CliError::Nifi(nifi_rust_client::NifiError::Timeout { .. })
        ));
    }
}
