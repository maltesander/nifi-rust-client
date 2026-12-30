#![deny(missing_docs)]
//! Bulk start, stop, enable and disable actions for process groups.
//!
//! These functions return as soon as NiFi has accepted the request. They do not
//! wait for the components to change state. Combine them with [`crate::wait`] for
//! that.
//!
//! With the `dynamic` feature the functions take a `DynamicClient` and have a
//! `_dynamic` suffix.

#[cfg(not(feature = "dynamic"))]
pub use helpers::{
    disable_all_controller_services, enable_all_controller_services, start_process_group,
    stop_process_group,
};

#[cfg(feature = "dynamic")]
pub use helpers::{
    disable_all_controller_services as disable_all_controller_services_dynamic,
    enable_all_controller_services as enable_all_controller_services_dynamic,
    start_process_group as start_process_group_dynamic,
    stop_process_group as stop_process_group_dynamic,
};

mod helpers {
    // The state field is an enum in static mode and a string in dynamic mode.
    // `.into()` covers both but does nothing in static mode.
    #![cfg_attr(not(feature = "dynamic"), allow(clippy::useless_conversion))]

    use crate::NifiError;
    use crate::mode::Client;
    use crate::mode::types::{
        ActivateControllerServicesEntity, ActivateControllerServicesEntityState,
        ScheduleComponentsEntity, ScheduleComponentsEntityState,
    };

    /// Start all authorized processors in the given process group.
    ///
    /// Sends `PUT /flow/process-groups/{id}` with state `RUNNING`.
    pub async fn start_process_group(
        client: &Client,
        group_id: &str,
    ) -> Result<ScheduleComponentsEntity, NifiError> {
        let body = ScheduleComponentsEntity {
            id: Some(group_id.to_string()),
            state: Some(ScheduleComponentsEntityState::Running.into()),
            ..Default::default()
        };
        client.flow().schedule_components(group_id, &body).await
    }

    /// Stop all processors in the given process group.
    ///
    /// Sends `PUT /flow/process-groups/{id}` with state `STOPPED`.
    pub async fn stop_process_group(
        client: &Client,
        group_id: &str,
    ) -> Result<ScheduleComponentsEntity, NifiError> {
        let body = ScheduleComponentsEntity {
            id: Some(group_id.to_string()),
            state: Some(ScheduleComponentsEntityState::Stopped.into()),
            ..Default::default()
        };
        client.flow().schedule_components(group_id, &body).await
    }

    /// Enable all authorized controller services in the given process group.
    ///
    /// Sends `PUT /flow/process-groups/{id}/controller-services` with state
    /// `ENABLED`.
    pub async fn enable_all_controller_services(
        client: &Client,
        group_id: &str,
    ) -> Result<ActivateControllerServicesEntity, NifiError> {
        let body = ActivateControllerServicesEntity {
            id: Some(group_id.to_string()),
            state: Some(ActivateControllerServicesEntityState::Enabled.into()),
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
        client: &Client,
        group_id: &str,
    ) -> Result<ActivateControllerServicesEntity, NifiError> {
        let body = ActivateControllerServicesEntity {
            id: Some(group_id.to_string()),
            state: Some(ActivateControllerServicesEntityState::Disabled.into()),
            ..Default::default()
        };
        client
            .flow()
            .activate_controller_services(group_id, &body)
            .await
    }
}
