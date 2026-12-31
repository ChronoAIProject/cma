//! The ordinary and lifecycle publishers use the same durable retry policy.
use super::fenced_timeout::{OperationContext, PhaseBError};
#[cfg(test)]
use super::support::WorkerFailure;
use super::SandboxWorker;
#[cfg(test)]
use crate::sandbox::work_retry::{sandbox_class, RetryTelemetry};
use cma_sandbox_ops::worker::retry::{
    initial_home_recheck_enabled, initial_native_home, initial_native_retry_class,
};
#[cfg(test)]
use cma_sandbox_ops::worker::startup_hold;
#[cfg(test)]
use layer2_core::sandbox::lifecycle::MajorOpKind;
#[cfg(test)]
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryDecision};
use layer2_core::sandbox::Sandbox;
use std::time::Duration;
#[cfg(test)]
use std::time::SystemTime;

#[cfg(test)]
impl SandboxWorker {
    pub(super) fn is_image_rotation(sandbox: &Sandbox) -> bool {
        sandbox
            .in_flight_operation()
            .is_some_and(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
    }

    pub(super) fn retry_decision(
        &self,
        sandbox: &Sandbox,
        failure: &WorkerFailure,
        base: Duration,
    ) -> WorkRetryDecision {
        if self.native_retry_class(sandbox, failure).is_some() {
            return WorkRetryDecision {
                delay: base.min(Duration::from_secs(1)),
                parked: false,
            };
        }
        let floor = if failure.is_startup_hold() {
            startup_hold::delay(base, sandbox.work.attempts)
        } else {
            base
        };
        if !self.config.work_retry_policy_enabled && !Self::is_image_rotation(sandbox) {
            return WorkRetryDecision {
                delay: floor,
                parked: false,
            };
        }
        let mut decision = work_retry_policy(
            sandbox_class(sandbox),
            failure.retry_kind(),
            sandbox.work.attempts,
            base,
        );
        if failure.is_startup_hold() {
            decision.delay = decision.delay.max(floor);
        }
        decision
    }

    pub(super) fn retry_telemetry(
        &self,
        sandbox: &Sandbox,
        failure: &WorkerFailure,
        decision: WorkRetryDecision,
        now: SystemTime,
    ) -> Option<RetryTelemetry> {
        (self.config.work_retry_policy_enabled || Self::is_image_rotation(sandbox)).then(|| {
            RetryTelemetry::sandbox(
                sandbox,
                failure.retry_kind(),
                decision,
                now + decision.delay,
            )
        })
    }
}

impl SandboxWorker {
    #[cfg(test)]
    pub(super) fn native_retry_class(
        &self,
        sandbox: &Sandbox,
        failure: &WorkerFailure,
    ) -> Option<&'static str> {
        if !failure.native_claim_pending() {
            return None;
        }
        self.initial_native_retry_class(sandbox, sandbox.work.attempts)
    }

    pub(super) fn initial_home_recheck_enabled(&self, sandbox: &Sandbox, attempt: u32) -> bool {
        initial_home_recheck_enabled(
            sandbox,
            self.config.native_home_readiness_recheck_enabled,
            self.config.native_create_retry_enabled,
            attempt,
        )
    }

    pub(super) fn cold_home_failure(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        observed: layer3_adapter::AdapterError,
        started: tokio::time::Instant,
    ) -> PhaseBError {
        use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
        let pending = matches!(
            &observed,
            layer3_adapter::AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending)
        );
        let failure = super::native_create::provider_failure(ctx, observed);
        if !matches!(failure, PhaseBError::RetryAfter(_))
            || initial_native_home(sandbox).is_none_or(|home| home.receipt.is_some())
        {
            return failure;
        }
        // Mint can still be in flight after the observation. Carry the due
        // instant across the join so mint latency cannot extend the delay.
        let class = pending
            .then(|| self.initial_native_retry_class(sandbox, ctx.attempt))
            .flatten();
        let ready_at = if class.is_some() {
            tokio::time::Instant::now() + self.config.retry_delay.min(Duration::from_secs(1))
        } else {
            started + self.config.retry_delay
        };
        PhaseBError::RetryNativeHomeAt { ready_at, class }
    }

    pub(super) fn initial_native_retry_class(
        &self,
        sandbox: &Sandbox,
        attempt: u32,
    ) -> Option<&'static str> {
        initial_native_retry_class(sandbox, self.config.native_create_retry_enabled, attempt)
    }

    #[cfg(test)]
    pub(in crate::sandbox) fn native_retry_delay_for_test(
        &self,
        sandbox: &Sandbox,
        error: layer3_adapter::AdapterError,
    ) -> Duration {
        self.retry_decision(
            sandbox,
            &super::support::adapter_failure(error),
            self.config.retry_delay,
        )
        .delay
    }
}

#[cfg(test)]
fn rounded_observation(observed: SystemTime) -> SystemTime {
    // Durable due times have whole-second precision. Round up so truncation
    // cannot turn a one-second delay into an immediate scheduler retry.
    let elapsed = observed
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    SystemTime::UNIX_EPOCH
        + Duration::from_secs(elapsed.as_secs() + u64::from(elapsed.subsec_nanos() > 0))
}

#[cfg(test)]
mod tests {
    use super::super::support::{
        adapter_failure, credential_failure, dependency_failure, WorkerFailure,
    };
    use crate::sandbox::{credential::CredentialError, worker::SandboxDependencyError};
    use layer2_core::sandbox::work_retry::WorkRetryFailure;
    use layer3_adapter::AdapterError;

    #[test]
    fn native_create_retry_rounds_completion_up_to_durable_clock_precision() {
        use std::time::{Duration, SystemTime};
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        assert_eq!(super::rounded_observation(at), at);
        assert_eq!(
            super::rounded_observation(at + Duration::from_millis(1)),
            at + Duration::from_secs(1)
        );
        assert_eq!(
            super::rounded_observation(at + Duration::from_millis(999)),
            at + Duration::from_secs(1)
        );
    }

    #[test]
    fn work_retry_classifies_external_refusals_without_changing_terminal_disposition() {
        let security = credential_failure(CredentialError::Security("fixture refusal".into()));
        assert_eq!(security.retry_kind(), WorkRetryFailure::ExternalAction);
        assert!(!security.is_retryable());
        let replaced = adapter_failure(AdapterError::Unavailable(
            "retiring native runtime process was replaced".into(),
        ));
        assert!(replaced.is_retryable());
        assert_eq!(replaced.retry_kind(), WorkRetryFailure::ExternalAction);
        assert_eq!(
            dependency_failure(SandboxDependencyError::AgentsStopping).retry_kind(),
            WorkRetryFailure::Waiting
        );
        assert_eq!(
            dependency_failure(SandboxDependencyError::Transient(
                "sandbox agents are still stopping".into()
            ))
            .retry_kind(),
            WorkRetryFailure::Waiting
        );
        assert_eq!(
            WorkerFailure::waiting("writer resume pending").retry_kind(),
            WorkRetryFailure::Waiting
        );
        assert_eq!(
            adapter_failure(AdapterError::Unavailable("network".into())).retry_kind(),
            WorkRetryFailure::Transient
        );
    }
}
