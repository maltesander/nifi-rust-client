#![deny(missing_docs)]
//! Polling helpers for NiFi state transitions and async requests.
//!
//! Each helper polls one resource until a condition is met, or until
//! [`WaitConfig::timeout`] elapses (then it returns [`NifiError::Timeout`]).
//!
//! In static mode the helpers take a [`NifiClient`](crate::NifiClient). With the
//! `dynamic` feature they take a `DynamicClient` and have a `_dynamic` suffix.
//!
//! ```no_run
//! # #[cfg(not(feature = "dynamic"))]
//! # async fn example(client: nifi_rust_client::NifiClient) -> Result<(), nifi_rust_client::NifiError> {
//! use std::time::Duration;
//! use nifi_rust_client::wait::{self, ProcessorTargetState, WaitConfig};
//!
//! let config = WaitConfig {
//!     timeout: Duration::from_secs(60),
//!     poll_interval: Duration::from_millis(250),
//!     ..Default::default()
//! };
//! let processor =
//!     wait::processor_state(&client, "processor-id", ProcessorTargetState::Running, config).await?;
//! # let _ = processor;
//! # Ok(())
//! # }
//! ```
//!
//! # Async requests
//!
//! NiFi runs long operations as request objects: a `POST` creates the request, a
//! `GET` polls it and a `DELETE` removes it. The helpers for such requests cover
//! the last two steps and return the final request object.
//!
//! - If the request reports a `failureReason`, the helper returns
//!   [`NifiError::Api`] with status 500 and the reason in the message.
//! - If [`WaitConfig::cleanup`] is set (the default), the helper sends the
//!   `DELETE` once polling ends, whether it succeeded, failed or timed out.
//!   Errors from that `DELETE` are logged and otherwise ignored.
//!
//! **A timeout with cleanup cancels the operation.** NiFi stops an unfinished
//! request when it is deleted: the current step completes, later steps do not
//! run. A parameter context update, a flow version change or a drop request can
//! then be left partly applied. Choose a timeout that fits the operation, or set
//! `cleanup` to `false` and delete the request yourself.

use std::time::Duration;

use reqwest::StatusCode;

use crate::NifiError;

/// Status reported when an async request has a `failureReason`. There is no real
/// HTTP error in that case, so a 500 stands in for it.
const STATUS_OPERATION_FAILED: u16 = StatusCode::INTERNAL_SERVER_ERROR.as_u16();

mod helpers;

#[cfg(not(feature = "dynamic"))]
pub use helpers::{
    controller_service_state, controller_service_verify_config, empty_all_connections,
    flow_analysis_rule_verify_config, flowfile_drop, flowfile_listing, parameter_context_update,
    parameter_context_validation, parameter_provider_apply_parameters,
    parameter_provider_verify_config, process_group_controller_services_state, process_group_state,
    processor_state, processor_verify_config, provenance_lineage, provenance_query,
    reporting_task_verify_config, versioned_flow_revert, versioned_flow_update,
};

#[cfg(feature = "dynamic")]
pub use helpers::{
    controller_service_state as controller_service_state_dynamic,
    controller_service_verify_config as controller_service_verify_config_dynamic,
    empty_all_connections as empty_all_connections_dynamic,
    flow_analysis_rule_verify_config as flow_analysis_rule_verify_config_dynamic,
    flowfile_drop as flowfile_drop_dynamic, flowfile_listing as flowfile_listing_dynamic,
    parameter_context_update as parameter_context_update_dynamic,
    parameter_context_validation as parameter_context_validation_dynamic,
    parameter_provider_apply_parameters as parameter_provider_apply_parameters_dynamic,
    parameter_provider_verify_config as parameter_provider_verify_config_dynamic,
    process_group_controller_services_state as process_group_controller_services_state_dynamic,
    process_group_state as process_group_state_dynamic, processor_state as processor_state_dynamic,
    processor_verify_config as processor_verify_config_dynamic,
    provenance_lineage as provenance_lineage_dynamic, provenance_query as provenance_query_dynamic,
    reporting_task_verify_config as reporting_task_verify_config_dynamic,
    versioned_flow_revert as versioned_flow_revert_dynamic,
    versioned_flow_update as versioned_flow_update_dynamic,
};

// ── Configuration ──────────────────────────────────────────────────────────

/// Configuration for polling helpers.
///
/// `WaitConfig::default()` yields a 30-second timeout, 500ms poll interval,
/// no initial delay, and cleanup enabled (for async-query helpers).
#[derive(Debug, Clone)]
pub struct WaitConfig {
    /// Maximum total time before returning [`NifiError::Timeout`].
    pub timeout: Duration,
    /// Delay between polls once the initial delay has elapsed.
    pub poll_interval: Duration,
    /// Delay before the first poll. Useful when a state transition is
    /// known to take a minimum amount of time.
    pub initial_delay: Duration,
    /// Whether async-request helpers delete the request object when polling ends.
    ///
    /// On a timeout this cancels the running operation, see
    /// [async requests](self#async-requests). The state helpers ignore this
    /// setting because they have nothing to clean up.
    pub cleanup: bool,
}

impl Default for WaitConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            poll_interval: Duration::from_millis(500),
            initial_delay: Duration::ZERO,
            cleanup: true,
        }
    }
}

// ── Target-state enums ─────────────────────────────────────────────────────

/// The subset of processor states users can legitimately wait for.
///
/// Transient / command states (e.g. `RUN_ONCE`) are intentionally omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessorTargetState {
    /// Processor is scheduled and running.
    Running,
    /// Processor is stopped.
    Stopped,
    /// Processor is disabled.
    Disabled,
}

impl ProcessorTargetState {
    /// The server wire value (e.g. `"RUNNING"`).
    pub(crate) fn wire_value(&self) -> &'static str {
        use crate::mode::types::ProcessorDtoState;

        match self {
            Self::Running => ProcessorDtoState::Running.as_str(),
            Self::Stopped => ProcessorDtoState::Stopped.as_str(),
            Self::Disabled => ProcessorDtoState::Disabled.as_str(),
        }
    }
}

/// The subset of controller-service states users can legitimately wait for.
///
/// `Enabling` and `Disabling` are transient states the client polls
/// through and are not valid targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerServiceTargetState {
    /// Service is enabled (steady state).
    Enabled,
    /// Service is disabled (steady state).
    Disabled,
}

impl ControllerServiceTargetState {
    /// The server wire value (e.g. `"ENABLED"`).
    pub(crate) fn wire_value(&self) -> &'static str {
        use crate::mode::types::ControllerServiceDtoState;

        match self {
            Self::Enabled => ControllerServiceDtoState::Enabled.as_str(),
            Self::Disabled => ControllerServiceDtoState::Disabled.as_str(),
        }
    }
}

/// Run-state a process group can be waited into via its aggregate counts.
///
/// Only the two steady states that `bulk::start_process_group` and
/// `bulk::stop_process_group` lead to are available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessGroupTargetState {
    /// All startable components scheduled and running.
    Running,
    /// All components stopped.
    Stopped,
}

impl ProcessGroupTargetState {
    /// The server wire value (`"RUNNING"` / `"STOPPED"`), used in the
    /// operation label surfaced by [`NifiError::Timeout`].
    pub(crate) fn wire_value(&self) -> &'static str {
        match self {
            Self::Running => "RUNNING",
            Self::Stopped => "STOPPED",
        }
    }
}

// ── Polling primitive ──────────────────────────────────────────────────────

/// What a single poll decided.
#[derive(Debug)]
enum PollOutcome {
    /// Keep polling.
    Pending,
    /// Done, return the fetched value.
    Ready,
    /// Give up and return this error.
    Failed(NifiError),
}

impl PollOutcome {
    fn ready_if(done: bool) -> Self {
        if done { Self::Ready } else { Self::Pending }
    }
}

/// Call `fetch` until `done` reports a final outcome or the timeout elapses.
///
/// The timeout starts after `initial_delay`, so the delay does not shorten the
/// polling window. The last sleep is cut to the remaining time, and a request
/// that is still running at the deadline is dropped.
async fn poll_until<T, FetchFn, FetchFut>(
    config: &WaitConfig,
    operation: &str,
    fetch: FetchFn,
    done: impl Fn(&T) -> PollOutcome,
) -> Result<T, NifiError>
where
    FetchFn: Fn() -> FetchFut,
    FetchFut: core::future::Future<Output = Result<T, NifiError>>,
{
    if !config.initial_delay.is_zero() {
        tokio::time::sleep(config.initial_delay).await;
    }

    let deadline = tokio::time::Instant::now() + config.timeout;

    loop {
        let Ok(value) = tokio::time::timeout_at(deadline, fetch()).await else {
            return Err(NifiError::Timeout {
                operation: operation.to_string(),
            });
        };
        let value = value?;
        match done(&value) {
            PollOutcome::Ready => return Ok(value),
            PollOutcome::Failed(e) => return Err(e),
            PollOutcome::Pending => {}
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(NifiError::Timeout {
                operation: operation.to_string(),
            });
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let next = core::cmp::min(config.poll_interval, remaining);
        tokio::time::sleep(next).await;
    }
}

/// Poll an async request until it is terminal, then clean it up.
///
/// The cleanup DELETE runs after success, failure and timeout alike when
/// [`WaitConfig::cleanup`] is set. Its errors are logged, not returned, so they
/// cannot hide the poll result.
async fn poll_request<T, FetchFut, D, DeleteFut>(
    config: &WaitConfig,
    name: &str,
    target: &str,
    fetch: impl Fn() -> FetchFut,
    done: impl Fn(&T) -> PollOutcome,
    delete: impl FnOnce() -> DeleteFut,
) -> Result<T, NifiError>
where
    FetchFut: Future<Output = Result<T, NifiError>>,
    DeleteFut: Future<Output = Result<D, NifiError>>,
{
    let operation = format!("wait_for_{name}({target})");
    let result = poll_until(config, &operation, fetch, done).await;
    if config.cleanup
        && let Err(error) = delete().await
    {
        tracing::warn!(operation, target, %error, "cleanup request failed, ignoring");
    }
    result
}

// ── Shared outcome predicate ───────────────────────────────────────────────

/// Outcome of an async request with a completion flag and a `failureReason`.
///
/// A failure reason is final regardless of the flag. A missing flag means NiFi
/// has not filled it in yet, so polling continues. `op_kind` names the operation
/// in the error message, for example `"drop request"`.
fn terminal_outcome(
    terminal: Option<bool>,
    failure_reason: Option<&str>,
    op_kind: &str,
) -> PollOutcome {
    if let Some(reason) = failure_reason {
        return PollOutcome::Failed(NifiError::Api {
            status: STATUS_OPERATION_FAILED,
            message: format!("{op_kind} failed: {reason}"),
        });
    }
    PollOutcome::ready_if(terminal.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Callers spawn these futures on multi-threaded runtimes.
    #[test]
    fn helper_futures_are_send() {
        fn assert_send<T: Send>(_: T) {}
        fn check(client: &crate::mode::Client) {
            let config = WaitConfig::default;
            assert_send(helpers::flowfile_drop(client, "q", "r", config()));
            assert_send(helpers::processor_state(
                client,
                "p",
                ProcessorTargetState::Running,
                config(),
            ));
        }
        let _ = check;
    }

    #[tokio::test]
    async fn poll_until_returns_ok_on_first_ready() {
        let config = WaitConfig {
            timeout: Duration::from_secs(1),
            poll_interval: Duration::from_millis(10),
            initial_delay: Duration::ZERO,
            cleanup: true,
        };
        let fetch = || async { Ok::<i32, NifiError>(42) };
        let done = |v: &i32| {
            if *v == 42 {
                PollOutcome::Ready
            } else {
                PollOutcome::Pending
            }
        };
        let result = poll_until(&config, "op", fetch, done).await.unwrap();
        assert_eq!(result, 42);
    }

    #[tokio::test]
    async fn poll_until_polls_until_ready() {
        let counter = Arc::new(AtomicUsize::new(0));
        let config = WaitConfig {
            timeout: Duration::from_secs(1),
            poll_interval: Duration::from_millis(5),
            initial_delay: Duration::ZERO,
            cleanup: true,
        };
        let c = Arc::clone(&counter);
        let fetch = move || {
            let c = Arc::clone(&c);
            async move {
                let n = c.fetch_add(1, Ordering::SeqCst);
                Ok::<usize, NifiError>(n)
            }
        };
        let done = |v: &usize| {
            if *v >= 3 {
                PollOutcome::Ready
            } else {
                PollOutcome::Pending
            }
        };
        let result = poll_until(&config, "op", fetch, done).await.unwrap();
        assert_eq!(result, 3);
        assert_eq!(counter.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn poll_until_times_out() {
        let config = WaitConfig {
            timeout: Duration::from_millis(50),
            poll_interval: Duration::from_millis(10),
            initial_delay: Duration::ZERO,
            cleanup: true,
        };
        let fetch = || async { Ok::<i32, NifiError>(0) };
        let done = |_: &i32| PollOutcome::Pending;
        let err = poll_until(&config, "test_op", fetch, done)
            .await
            .unwrap_err();
        match err {
            NifiError::Timeout { operation } => assert_eq!(operation, "test_op"),
            other => panic!("expected Timeout, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn poll_until_propagates_failed_outcome() {
        let config = WaitConfig::default();
        let fetch = || async { Ok::<i32, NifiError>(1) };
        let done = |_: &i32| {
            PollOutcome::Failed(NifiError::Api {
                status: 500,
                message: "boom".to_string(),
            })
        };
        let err = poll_until(&config, "op", fetch, done).await.unwrap_err();
        match err {
            NifiError::Api { status, message } => {
                assert_eq!(status, 500);
                assert_eq!(message, "boom");
            }
            other => panic!("expected Api, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn poll_until_propagates_fetch_error() {
        let config = WaitConfig::default();
        let fetch = || async {
            Err::<i32, NifiError>(NifiError::Api {
                status: 404,
                message: "not found".to_string(),
            })
        };
        let done = |_: &i32| PollOutcome::Pending;
        let err = poll_until(&config, "op", fetch, done).await.unwrap_err();
        assert!(matches!(err, NifiError::Api { status: 404, .. }));
    }

    /// The timeout must not start before `initial_delay` has elapsed, even when the
    /// delay is longer than the timeout.
    #[tokio::test]
    async fn poll_until_initial_delay_does_not_consume_timeout_window() {
        let config = WaitConfig {
            timeout: Duration::from_millis(80),
            poll_interval: Duration::from_millis(10),
            initial_delay: Duration::from_millis(120),
            cleanup: true,
        };
        let counter = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&counter);
        let fetch = move || {
            let c = Arc::clone(&c);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok::<i32, NifiError>(0)
            }
        };
        let done = |_: &i32| PollOutcome::Pending;
        let err = poll_until(&config, "delayed_op", fetch, done)
            .await
            .unwrap_err();
        assert!(matches!(err, NifiError::Timeout { .. }));
        // 80ms timeout with a 10ms tick gives about 8 polls.
        let n = counter.load(Ordering::SeqCst);
        assert!(
            n >= 3,
            "expected several polls within the timeout window after initial_delay, got {n}"
        );
    }

    /// A failure reason is final whatever the completion flag says.
    #[test]
    fn parameter_context_update_outcome_failure_reason_is_terminal() {
        // complete: None, failureReason: Some
        if let PollOutcome::Failed(NifiError::Api { status, message }) =
            terminal_outcome(None, Some("boom"), "parameter context update")
        {
            assert_eq!(status, STATUS_OPERATION_FAILED);
            assert_eq!(message, "parameter context update failed: boom");
        } else {
            panic!("expected Failed(Api) for (complete=None, failure=Some)");
        }

        // complete: Some(false), failureReason: Some (also terminal)
        if let PollOutcome::Failed(NifiError::Api { message, .. }) =
            terminal_outcome(Some(false), Some("nope"), "parameter context update")
        {
            assert!(message.contains("nope"));
        } else {
            panic!("expected Failed(Api) for (complete=Some(false), failure=Some)");
        }

        // complete: Some(true), failureReason: Some (failure still wins)
        if let PollOutcome::Failed(NifiError::Api { message, .. }) = terminal_outcome(
            Some(true),
            Some("failed-after-complete"),
            "parameter context update",
        ) {
            assert!(message.contains("failed-after-complete"));
        } else {
            panic!("expected Failed(Api) for (complete=Some(true), failure=Some)");
        }
    }

    /// Without a failure reason only the completion flag counts.
    #[test]
    fn parameter_context_update_outcome_no_failure_reason_paths() {
        assert!(matches!(
            terminal_outcome(Some(true), None, "parameter context update"),
            PollOutcome::Ready
        ));
        assert!(matches!(
            terminal_outcome(Some(false), None, "parameter context update"),
            PollOutcome::Pending
        ));
        assert!(matches!(
            terminal_outcome(None, None, "parameter context update"),
            PollOutcome::Pending
        ));
    }

    #[tokio::test]
    async fn poll_until_honors_initial_delay() {
        let config = WaitConfig {
            timeout: Duration::from_secs(1),
            poll_interval: Duration::from_millis(10),
            initial_delay: Duration::from_millis(30),
            cleanup: true,
        };
        let counter = Arc::new(AtomicUsize::new(0));
        let start = tokio::time::Instant::now();
        let c = Arc::clone(&counter);
        let fetch = move || {
            let c = Arc::clone(&c);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok::<i32, NifiError>(1)
            }
        };
        let done = |_: &i32| PollOutcome::Ready;
        let _ = poll_until(&config, "op", fetch, done).await.unwrap();
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(25),
            "initial_delay not honored, elapsed = {elapsed:?}"
        );
        assert_eq!(counter.load(Ordering::SeqCst), 1);
    }
}
