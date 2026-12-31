//! Native Home retry scheduling for an original cold Create attempt.
use cma_operation_runner::fenced_timeout::PhaseBError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
use layer3_adapter::AdapterError;
use std::time::Duration;
use tokio::time::Instant;

use super::retry::{initial_native_home, initial_native_retry_class};
use super::retry_rules::{
    cold_home_unpublished, cold_home_wake, relative_create_retry, ColdHomeReadiness, ColdHomeWake,
};

/// The original attempt and its configured base delay.
pub struct ColdHomeRetry {
    pub attempt: u32,
    pub enabled: bool,
    pub delay: Duration,
    pub started: Instant,
}

// formal: blocked — Project the exact foreign Adapter and Runtime Wire readiness variants before applying cold_home_wake. | layer3_adapter::AdapterError | cold_home_wake | retry_worker::cold_home_readiness_preserves_every_adapter_reason
pub fn cold_home_readiness(observed: &AdapterError) -> ColdHomeReadiness {
    let AdapterError::NativeClaimNotReady(reason) = observed else {
        return ColdHomeReadiness::Other;
    };
    match reason {
        NativeClaimGuardReason::Pending => ColdHomeReadiness::Pending,
        NativeClaimGuardReason::TimedOut
        | NativeClaimGuardReason::Unschedulable
        | NativeClaimGuardReason::CrashLoop
        | NativeClaimGuardReason::ContainerBlocked
        | NativeClaimGuardReason::Restarting
        | NativeClaimGuardReason::Inactive => ColdHomeReadiness::Other,
    }
}

// formal: blocked — Map the original Adapter failure and sample the monotonic clock only after qualifying the original retry, Home and wake policy. | tokio::time::Instant | relative_create_retry, cold_home_unpublished and cold_home_wake | retry_worker::cold_home_driver_keeps_the_original_failure_without_a_qualified_home
pub fn cold_home_failure(
    sandbox: &Sandbox,
    observed: AdapterError,
    retry: ColdHomeRetry,
    provider_failure: impl FnOnce(AdapterError) -> PhaseBError<Duration, Instant>,
) -> PhaseBError<Duration, Instant> {
    let readiness = cold_home_readiness(&observed);
    let failure = provider_failure(observed);
    if !relative_create_retry(&failure) {
        return failure;
    }
    let confirmed = initial_native_home(sandbox).map(|home| home.receipt.is_some());
    if !cold_home_unpublished(confirmed) {
        return failure;
    }

    let class = match readiness {
        ColdHomeReadiness::Pending => {
            initial_native_retry_class(sandbox, retry.enabled, retry.attempt)
        }
        ColdHomeReadiness::Other => None,
    };
    // The stable due time is computed before the caller joins any mint.
    let (ready_at, class) = match cold_home_wake(readiness, class, retry.delay.as_nanos()) {
        ColdHomeWake::FromStart => (retry.started + retry.delay, None),
        ColdHomeWake::FromObservation { class, delay_nanos } => (
            Instant::now() + Duration::from_nanos(delay_nanos),
            Some(class),
        ),
    };
    PhaseBError::RetryNativeHomeAt { ready_at, class }
}
