//! The polling helpers behind the public functions of [`crate::wait`].
//!
//! Each helper is written once against the client and types of the active
//! mode. `wait` re-exports it under its plain name in static mode and with a
//! `_dynamic` suffix in dynamic mode.

use std::cell::Cell;
use std::time::Duration;

use tokio::time::Instant;

use super::{
    ControllerServiceTargetState, PollOutcome, ProcessGroupTargetState, ProcessorTargetState,
    WaitConfig, poll_request, poll_until, terminal_outcome,
};
use crate::NifiError;
use crate::mode::Client;
use crate::mode::types::{
    ControllerServiceDtoState, ControllerServiceDtoValidationStatus, ControllerServiceEntity,
    ControllerServicesEntity, DropRequestDto, LineageDto, ListingRequestDto,
    ParameterContextUpdateRequestEntity, ParameterContextValidationRequestEntity,
    ParameterProviderApplyParametersRequestDto, ProcessGroupEntity, ProcessorEntity, ProvenanceDto,
    VerifyConfigRequestDto, VersionedFlowUpdateRequestEntity,
};

/// Poll a processor until its state matches `target`.
///
/// Fetches `GET /processors/{id}` on each tick and returns the final entity.
/// Returns [`NifiError::Timeout`] on timeout, or the fetch error if NiFi
/// answers with a non-2xx status.
pub async fn processor_state(
    client: &Client,
    processor_id: &str,
    target: ProcessorTargetState,
    config: WaitConfig,
) -> Result<ProcessorEntity, NifiError> {
    let wire = target.wire_value();
    let op = format!("wait_for_processor_state({processor_id}, {wire})");
    let api = client.processors();
    poll_until(
        &config,
        &op,
        || api.get_processor(processor_id),
        |entity: &ProcessorEntity| {
            let state = entity.component.as_ref().and_then(|c| c.state.as_ref());
            PollOutcome::ready_if(state.is_some_and(|s| s.as_str() == wire))
        },
    )
    .await
}

/// Poll a controller service until its state matches `target`.
///
/// Fetches `GET /controller-services/{id}` on each tick and returns the final
/// entity. The transient `ENABLING` and `DISABLING` states are polled through.
pub async fn controller_service_state(
    client: &Client,
    service_id: &str,
    target: ControllerServiceTargetState,
    config: WaitConfig,
) -> Result<ControllerServiceEntity, NifiError> {
    let wire = target.wire_value();
    let op = format!("wait_for_controller_service_state({service_id}, {wire})");
    let api = client.controller_services();
    poll_until(
        &config,
        &op,
        || api.get_controller_service(service_id, None),
        |entity: &ControllerServiceEntity| {
            let state = entity.component.as_ref().and_then(|c| c.state.as_ref());
            PollOutcome::ready_if(state.is_some_and(|s| s.as_str() == wire))
        },
    )
    .await
}

/// Poll a process group until its aggregate component counts reach `target`.
///
/// Fetches `GET /process-groups/{id}` on each tick. `Running` is satisfied when
/// `stopped_count == 0`, `Stopped` when `running_count == 0`. Invalid and
/// disabled components have their own counts, so the wait does not hang on
/// components that cannot transition. Remote-port state is not considered.
///
/// Returns the final entity, or [`NifiError::Timeout`] on timeout.
pub async fn process_group_state(
    client: &Client,
    pg_id: &str,
    target: ProcessGroupTargetState,
    config: WaitConfig,
) -> Result<ProcessGroupEntity, NifiError> {
    let op = format!(
        "wait_for_process_group_state({pg_id}, {})",
        target.wire_value()
    );
    let api = client.processgroups();
    poll_until(
        &config,
        &op,
        || api.get_process_group(pg_id),
        |entity: &ProcessGroupEntity| {
            let remaining = match target {
                ProcessGroupTargetState::Running => entity.stopped_count,
                ProcessGroupTargetState::Stopped => entity.running_count,
            };
            PollOutcome::ready_if(remaining == Some(0))
        },
    )
    .await
}

/// Poll a process group's controller services until all of them settle into
/// `target`.
///
/// Fetches `GET /flow/process-groups/{id}/controller-services` on each tick.
/// Services in the group and its descendant groups count, services inherited
/// from parent groups do not.
///
/// For `Disabled`, every service must be `DISABLED`. For `Enabled`, every
/// service must be `ENABLED` or unable to get there, that is have the validation
/// status `INVALID`. Such a service stays `DISABLED`, or `ENABLING` on NiFi 2.6.
/// The latter counts only after two seconds, because a service is also `INVALID`
/// while one that it depends on is still being enabled.
///
/// Returns immediately if the services are already in the target state or if
/// there are none. Returns [`NifiError::Timeout`] on timeout.
pub async fn process_group_controller_services_state(
    client: &Client,
    pg_id: &str,
    target: ControllerServiceTargetState,
    config: WaitConfig,
) -> Result<ControllerServicesEntity, NifiError> {
    const INVALID_GRACE: Duration = Duration::from_secs(2);

    let wire = target.wire_value();
    let op = format!("wait_for_process_group_controller_services_state({pg_id}, {wire})");
    let api = client.flow();
    // Since when only invalid services are still being enabled.
    let stuck_since = Cell::new(None);
    poll_until(
        &config,
        &op,
        || api.get_controller_services_from_group(pg_id, Some(false), Some(true), None, None),
        |entity: &ControllerServicesEntity| {
            let mut stuck = false;
            let mut services = entity.controller_services.iter().flatten();
            let settled = services.all(|service| {
                let Some(component) = service.component.as_ref() else {
                    return false;
                };
                let Some(state) = component.state.as_ref() else {
                    return false;
                };
                let state = state.as_str();
                if state == wire {
                    return true;
                }
                let invalid = component.validation_status.as_ref().is_some_and(|v| {
                    v.as_str() == ControllerServiceDtoValidationStatus::Invalid.as_str()
                });
                if target != ControllerServiceTargetState::Enabled || !invalid {
                    return false;
                }
                stuck |= state == ControllerServiceDtoState::Enabling.as_str();
                stuck || state == ControllerServiceDtoState::Disabled.as_str()
            });
            if !(settled && stuck) {
                stuck_since.set(None);
                return PollOutcome::ready_if(settled);
            }
            let since = stuck_since.get().unwrap_or_else(Instant::now);
            stuck_since.set(Some(since));
            PollOutcome::ready_if(since.elapsed() >= INVALID_GRACE)
        },
    )
    .await
}

/// Poll a parameter-context update request until it reaches a terminal state.
///
/// Polls `GET /parameter-contexts/{context_id}/update-requests/{request_id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn parameter_context_update(
    client: &Client,
    context_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<ParameterContextUpdateRequestEntity, NifiError> {
    let target = format!("{context_id}/{request_id}");
    let api = client.parametercontexts();
    poll_request(
        &config,
        "parameter_context_update",
        &target,
        || api.get_parameter_context_update(context_id, request_id),
        |entity: &ParameterContextUpdateRequestEntity| {
            let req = entity.request.as_ref();
            terminal_outcome(
                req.and_then(|r| r.complete),
                req.and_then(|r| r.failure_reason.as_deref()),
                "parameter context update",
            )
        },
        || api.delete_update_request(context_id, request_id, None),
    )
    .await
}

/// Poll a provenance query until it reports `finished == true`.
///
/// Polls `GET /provenance/{id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
///
/// NiFi reports query errors in `results.errors`. This helper does not turn
/// them into an error, so check that field on the returned value.
pub async fn provenance_query(
    client: &Client,
    query_id: &str,
    config: WaitConfig,
) -> Result<ProvenanceDto, NifiError> {
    let api = client.provenance();
    poll_request(
        &config,
        "provenance_query",
        query_id,
        || api.get_provenance(query_id, None, None, None),
        |dto: &ProvenanceDto| PollOutcome::ready_if(dto.finished.unwrap_or(false)),
        || api.delete_provenance(query_id, None),
    )
    .await
}

/// Poll a FlowFile-queue drop request until it reports `finished == true`.
///
/// Polls `GET /flowfile-queues/{id}/drop-requests/{drop-request-id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn flowfile_drop(
    client: &Client,
    queue_id: &str,
    drop_request_id: &str,
    config: WaitConfig,
) -> Result<DropRequestDto, NifiError> {
    let target = format!("{queue_id}/{drop_request_id}");
    let api = client.flowfilequeues();
    poll_request(
        &config,
        "flowfile_drop",
        &target,
        || api.get_drop_request(queue_id, drop_request_id),
        |dto: &DropRequestDto| {
            terminal_outcome(dto.finished, dto.failure_reason.as_deref(), "drop request")
        },
        || api.remove_drop_request(queue_id, drop_request_id),
    )
    .await
}

/// Poll a FlowFile-queue listing request until it reports `finished == true`.
///
/// Polls `GET /flowfile-queues/{id}/listing-requests/{listing-request-id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn flowfile_listing(
    client: &Client,
    queue_id: &str,
    listing_request_id: &str,
    config: WaitConfig,
) -> Result<ListingRequestDto, NifiError> {
    let target = format!("{queue_id}/{listing_request_id}");
    let api = client.flowfilequeues();
    poll_request(
        &config,
        "flowfile_listing",
        &target,
        || api.get_listing_request(queue_id, listing_request_id),
        |dto: &ListingRequestDto| {
            terminal_outcome(
                dto.finished,
                dto.failure_reason.as_deref(),
                "listing request",
            )
        },
        || api.delete_listing_request(queue_id, listing_request_id),
    )
    .await
}

/// Poll a process-group "empty all connections" drop request until finished.
///
/// Polls `GET /process-groups/{id}/empty-all-connections-requests/{drop-request-id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn empty_all_connections(
    client: &Client,
    process_group_id: &str,
    drop_request_id: &str,
    config: WaitConfig,
) -> Result<DropRequestDto, NifiError> {
    let target = format!("{process_group_id}/{drop_request_id}");
    let api = client.processgroups();
    poll_request(
        &config,
        "empty_all_connections",
        &target,
        || api.get_drop_all_flowfiles_request(process_group_id, drop_request_id),
        |dto: &DropRequestDto| {
            terminal_outcome(
                dto.finished,
                dto.failure_reason.as_deref(),
                "empty-all-connections request",
            )
        },
        || api.remove_drop_request(process_group_id, drop_request_id),
    )
    .await
}

/// Poll a provenance lineage query until it reports `finished == true`.
///
/// Polls `GET /provenance/lineage/{id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
///
/// NiFi reports query errors in `results.errors`. This helper does not turn
/// them into an error, so check that field on the returned value.
pub async fn provenance_lineage(
    client: &Client,
    lineage_id: &str,
    config: WaitConfig,
) -> Result<LineageDto, NifiError> {
    let api = client.provenance();
    poll_request(
        &config,
        "provenance_lineage",
        lineage_id,
        || api.get_lineage(lineage_id, None),
        |dto: &LineageDto| PollOutcome::ready_if(dto.finished.unwrap_or(false)),
        || api.delete_lineage(lineage_id, None),
    )
    .await
}

/// Poll a processor config-verification request until `complete == true`.
///
/// Polls `GET /processors/{id}/config/verification-requests/{requestId}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn processor_verify_config(
    client: &Client,
    processor_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<VerifyConfigRequestDto, NifiError> {
    let target = format!("{processor_id}/{request_id}");
    let api = client.processors();
    poll_request(
        &config,
        "processor_verify_config",
        &target,
        || api.get_verification_request(processor_id, request_id),
        |dto: &VerifyConfigRequestDto| {
            terminal_outcome(dto.complete, dto.failure_reason.as_deref(), "verification")
        },
        || api.delete_verification_request(processor_id, request_id),
    )
    .await
}

/// Poll a controller-service config-verification request until `complete == true`.
///
/// Polls `GET /controller-services/{id}/config/verification-requests/{requestId}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn controller_service_verify_config(
    client: &Client,
    service_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<VerifyConfigRequestDto, NifiError> {
    let target = format!("{service_id}/{request_id}");
    let api = client.controller_services();
    poll_request(
        &config,
        "controller_service_verify_config",
        &target,
        || api.get_verification_request(service_id, request_id),
        |dto: &VerifyConfigRequestDto| {
            terminal_outcome(dto.complete, dto.failure_reason.as_deref(), "verification")
        },
        || api.delete_verification_request(service_id, request_id),
    )
    .await
}

/// Poll a reporting-task config-verification request until `complete == true`.
///
/// Polls `GET /reporting-tasks/{id}/config/verification-requests/{requestId}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn reporting_task_verify_config(
    client: &Client,
    task_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<VerifyConfigRequestDto, NifiError> {
    let target = format!("{task_id}/{request_id}");
    let api = client.reportingtasks();
    poll_request(
        &config,
        "reporting_task_verify_config",
        &target,
        || api.get_verification_request(task_id, request_id),
        |dto: &VerifyConfigRequestDto| {
            terminal_outcome(dto.complete, dto.failure_reason.as_deref(), "verification")
        },
        || api.delete_verification_request(task_id, request_id),
    )
    .await
}

/// Poll a parameter-provider config-verification request until `complete == true`.
///
/// Polls `GET /parameter-providers/{id}/config/verification-requests/{requestId}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn parameter_provider_verify_config(
    client: &Client,
    provider_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<VerifyConfigRequestDto, NifiError> {
    let target = format!("{provider_id}/{request_id}");
    let api = client.parameterproviders();
    poll_request(
        &config,
        "parameter_provider_verify_config",
        &target,
        || api.get_verification_request(provider_id, request_id),
        |dto: &VerifyConfigRequestDto| {
            terminal_outcome(dto.complete, dto.failure_reason.as_deref(), "verification")
        },
        || api.delete_verification_request(provider_id, request_id),
    )
    .await
}

/// Poll a flow-analysis-rule config-verification request until `complete == true`.
///
/// Polls `GET /controller/flow-analysis-rules/{id}/config/verification-requests/{requestId}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn flow_analysis_rule_verify_config(
    client: &Client,
    rule_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<VerifyConfigRequestDto, NifiError> {
    let target = format!("{rule_id}/{request_id}");
    let api = client.controller();
    poll_request(
        &config,
        "flow_analysis_rule_verify_config",
        &target,
        || api.get_flow_analysis_rule_verification_request(rule_id, request_id),
        |dto: &VerifyConfigRequestDto| {
            terminal_outcome(dto.complete, dto.failure_reason.as_deref(), "verification")
        },
        || api.delete_flow_analysis_rule_verification_request(rule_id, request_id),
    )
    .await
}

/// Poll a parameter-provider apply-parameters request until `complete == true`.
///
/// Polls `GET /parameter-providers/{providerId}/apply-parameters-requests/{requestId}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn parameter_provider_apply_parameters(
    client: &Client,
    provider_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<ParameterProviderApplyParametersRequestDto, NifiError> {
    let target = format!("{provider_id}/{request_id}");
    let api = client.parameterproviders();
    poll_request(
        &config,
        "parameter_provider_apply_parameters",
        &target,
        || api.get_parameter_provider_apply_parameters_request(provider_id, request_id),
        |dto: &ParameterProviderApplyParametersRequestDto| {
            terminal_outcome(
                dto.complete,
                dto.failure_reason.as_deref(),
                "apply parameters",
            )
        },
        || api.delete_apply_parameters_request(provider_id, request_id, None),
    )
    .await
}

/// Poll a versioned-flow update request until `request.complete == true`.
///
/// Polls `GET /versions/update-requests/{id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn versioned_flow_update(
    client: &Client,
    request_id: &str,
    config: WaitConfig,
) -> Result<VersionedFlowUpdateRequestEntity, NifiError> {
    let api = client.versions();
    poll_request(
        &config,
        "versioned_flow_update",
        request_id,
        || api.get_update_request(request_id),
        |entity: &VersionedFlowUpdateRequestEntity| {
            let req = entity.request.as_ref();
            terminal_outcome(
                req.and_then(|r| r.complete),
                req.and_then(|r| r.failure_reason.as_deref()),
                "versioned flow update",
            )
        },
        || api.delete_update_request(request_id, None),
    )
    .await
}

/// Poll a versioned-flow revert request until `request.complete == true`.
///
/// Polls `GET /versions/revert-requests/{id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn versioned_flow_revert(
    client: &Client,
    request_id: &str,
    config: WaitConfig,
) -> Result<VersionedFlowUpdateRequestEntity, NifiError> {
    let api = client.versions();
    poll_request(
        &config,
        "versioned_flow_revert",
        request_id,
        || api.get_revert_request(request_id),
        |entity: &VersionedFlowUpdateRequestEntity| {
            let req = entity.request.as_ref();
            terminal_outcome(
                req.and_then(|r| r.complete),
                req.and_then(|r| r.failure_reason.as_deref()),
                "versioned flow revert",
            )
        },
        || api.delete_revert_request(request_id, None),
    )
    .await
}

/// Poll a parameter-context validation request until `request.complete == true`.
///
/// Polls `GET /parameter-contexts/{contextId}/validation-requests/{id}`.
/// Failures and cleanup are handled as described under
/// [async requests](crate::wait#async-requests).
pub async fn parameter_context_validation(
    client: &Client,
    context_id: &str,
    request_id: &str,
    config: WaitConfig,
) -> Result<ParameterContextValidationRequestEntity, NifiError> {
    let target = format!("{context_id}/{request_id}");
    let api = client.parametercontexts();
    poll_request(
        &config,
        "parameter_context_validation",
        &target,
        || api.get_validation_request(context_id, request_id),
        |entity: &ParameterContextValidationRequestEntity| {
            let req = entity.request.as_ref();
            terminal_outcome(
                req.and_then(|r| r.complete),
                req.and_then(|r| r.failure_reason.as_deref()),
                "parameter context validation",
            )
        },
        || api.delete_validation_request(context_id, request_id, None),
    )
    .await
}
