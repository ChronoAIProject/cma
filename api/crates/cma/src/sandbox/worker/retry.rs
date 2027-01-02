//! The ordinary and lifecycle publishers use the same durable retry policy.
use super::fenced_timeout::{OperationContext, PhaseBError};
#[cfg(test)]
use super::support::WorkerFailure;
use super::SandboxWorker;
#[cfg(test)]
use crate::sandbox::work_retry::{sandbox_class, RetryTelemetry};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_native_home_retry, ProvisionNativeHomeRetry, ProvisionNativeHomeRetryAction,
};
#[cfg(test)]
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryDecision};
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    Sandbox,
};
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
            super::startup_hold::delay(base, sandbox.work.attempts)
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
        if !failure.native_claim_pending {
            return None;
        }
        self.initial_native_retry_class(sandbox, sandbox.work.attempts)
    }

    pub(super) fn initial_home_recheck_enabled(&self, sandbox: &Sandbox, attempt: u32) -> bool {
        self.config.native_home_readiness_recheck_enabled
            && self.initial_native_retry_class(sandbox, attempt).is_some()
            && sandbox.lifecycle.home.as_ref().is_some_and(|home| {
                home.receipt.is_none()
                    && home
                        .native_pool
                        .as_ref()
                        .and_then(|pool| pool.claim.as_ref())
                        .is_some_and(|claim| claim.sandbox_name.is_some())
            })
    }

    // formal: blocked — Schedule native Home retries from the original start or the qualifying observation. | provider classification, native Home model and monotonic clock | provision_provider_failure selects the exact returned disposition before provision_native_home_retry decides the clock anchor and capped delay. | sandbox::worker_tests::native_pool_tests::assignment::native_create_retry_tests::provenance::native_create_retry_home_observation_outcomes_publish_due_time_without_changing_authority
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
        use ProvisionNativeHomeRetry as Observation;
        use ProvisionNativeHomeRetryAction as Action;
        let retryable = matches!(failure, PhaseBError::RetryAfter(_));
        let mut observed = Observation::Classified {
            failure,
            retryable,
            claim_pending: pending,
        };
        loop {
            observed = match provision_native_home_retry(observed) {
                Action::Return(failure) => return failure,
                Action::ReadHome(failure, claim_pending) => Observation::Home {
                    failure,
                    unresolved_native: initial_native_home(sandbox)
                        .is_some_and(|home| home.receipt.is_none()),
                    claim_pending,
                    configured: self.config.retry_delay,
                },
                Action::ReadClass => Observation::Class {
                    class: self.initial_native_retry_class(sandbox, ctx.attempt),
                    configured: self.config.retry_delay,
                    one_second: Duration::from_secs(1),
                    configured_below_cap: self.config.retry_delay <= Duration::from_secs(1),
                },
                Action::FromStart(delay) => {
                    return PhaseBError::RetryNativeHomeAt {
                        ready_at: started + delay,
                        class: None,
                    }
                }
                Action::FromObservation(delay, class) => {
                    return PhaseBError::RetryNativeHomeAt {
                        ready_at: tokio::time::Instant::now() + delay,
                        class: Some(class),
                    }
                }
            };
        }
    }

    pub(super) fn initial_native_retry_class(
        &self,
        sandbox: &Sandbox,
        attempt: u32,
    ) -> Option<&'static str> {
        (self.config.native_create_retry_enabled
            && attempt < 5
            && initial_native_home(sandbox).is_some())
        .then_some(
            if sandbox
                .profile
                .content
                .environment_variables
                .iter()
                .any(|entry| entry.name == "CMA_MACHINE_INCLUDED" && entry.value == "1")
            {
                "machine"
            } else {
                "plain"
            },
        )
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

fn initial_native_home(sandbox: &Sandbox) -> Option<&layer2_core::sandbox::SandboxHome> {
    let home = sandbox.lifecycle.home.as_deref()?;
    (is_provisioning_execution(sandbox)
        && sandbox.runtime.is_none()
        && sandbox.lifecycle.suspended_runtime.is_none()
        && sandbox.lifecycle.retirement_archive.is_none()
        && sandbox.lifecycle.interruption.is_none()
        && sandbox.lifecycle.home_recovery.is_none()
        && sandbox.lifecycle.unpublished_recovery.is_none()
        && sandbox.lifecycle.runtime_update.is_none()
        && sandbox.lifecycle.runtime_generation_high_water <= 1
        && sandbox.credential.key_generation == 0
        && !sandbox.credential.delivered
        && sandbox.credential.pending.is_none()
        && sandbox.credential.current.is_none()
        && home.retained_native_claim().is_some()
        && home.request.policy.is_native_vct()
        && home.validate(&sandbox.id).is_ok())
    .then_some(home)
}

fn is_provisioning_execution(sandbox: &Sandbox) -> bool {
    sandbox.in_flight_operation().is_some_and(|lease| {
        lease.op_kind == MajorOpKind::ProvisionSandbox && lease.phase == OpExecPhase::Executing
    })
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
