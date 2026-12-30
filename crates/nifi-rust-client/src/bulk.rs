#![deny(missing_docs)]
//! Bulk start, stop, enable and disable actions for process groups.
//!
//! These functions return as soon as NiFi has accepted the request. They do not
//! wait for the components to change state. Combine them with [`crate::wait`] for
//! that.

use crate::NifiClient;
use crate::NifiError;
use crate::types::{
    ActivateControllerServicesEntity, ActivateControllerServicesEntityState,
    ScheduleComponentsEntity, ScheduleComponentsEntityState,
};

/// Start all authorized processors in the given process group.
///
/// Sends `PUT /flow/process-groups/{id}` with state `RUNNING`.
pub async fn start_process_group(
    client: &NifiClient,
    group_id: &str,
) -> Result<ScheduleComponentsEntity, NifiError> {
    let body = ScheduleComponentsEntity {
        id: Some(group_id.to_string()),
        state: Some(ScheduleComponentsEntityState::Running),
        ..Default::default()
    };
    client.flow().schedule_components(group_id, &body).await
}

/// Stop all processors in the given process group.
///
/// Sends `PUT /flow/process-groups/{id}` with state `STOPPED`.
pub async fn stop_process_group(
    client: &NifiClient,
    group_id: &str,
) -> Result<ScheduleComponentsEntity, NifiError> {
    let body = ScheduleComponentsEntity {
        id: Some(group_id.to_string()),
        state: Some(ScheduleComponentsEntityState::Stopped),
        ..Default::default()
    };
    client.flow().schedule_components(group_id, &body).await
}

/// Enable all authorized controller services in the given process group.
///
/// Sends `PUT /flow/process-groups/{id}/controller-services` with state
/// `ENABLED`.
pub async fn enable_all_controller_services(
    client: &NifiClient,
    group_id: &str,
) -> Result<ActivateControllerServicesEntity, NifiError> {
    let body = ActivateControllerServicesEntity {
        id: Some(group_id.to_string()),
        state: Some(ActivateControllerServicesEntityState::Enabled),
        ..Default::default()
    };
    client
        .flow()
        .activate_controller_services(group_id, &body)
        .await
}

/// Disable all controller services in the given process group.
///
/// Sends `PUT /flow/process-groups/{id}/controller-services` with state
/// `DISABLED`.
pub async fn disable_all_controller_services(
    client: &NifiClient,
    group_id: &str,
) -> Result<ActivateControllerServicesEntity, NifiError> {
    let body = ActivateControllerServicesEntity {
        id: Some(group_id.to_string()),
        state: Some(ActivateControllerServicesEntityState::Disabled),
        ..Default::default()
    };
    client
        .flow()
        .activate_controller_services(group_id, &body)
        .await
}
