//! Application binding for the fenced operation driver.

pub(crate) use cma_core_store::sandbox_transactions::operation_phase_rules::confirmed_transition;
use layer2_core::sandbox::store::SandboxStoreError;

pub(super) use cma_operation_runner::fenced_timeout::native_retry_published;
pub(crate) use cma_operation_runner::fenced_timeout::{
    constructed, Confirmed, OperationContext, OperationResource, Outcome, ProviderObjectVersion,
    QuiescenceAuthority, QuiescenceProof, QuiescenceTarget, RollbackCause, RollbackConfirmation,
    TimeoutPersistence, RESTART_AGENT_ROLLBACK_HEADROOM_MS, START_AGENT_ROLLBACK_HEADROOM_MS,
};

pub(crate) type ExecError = cma_operation_runner::fenced_timeout::ExecError<SandboxStoreError>;
pub(crate) type QuiescenceEvidence = cma_operation_runner::fenced_timeout::QuiescenceEvidence;
pub(crate) type FencedTimeoutGuard<'a> =
    cma_operation_runner::fenced_timeout::FencedTimeoutGuard<'a, SandboxStoreError>;
pub(crate) type PhaseBError =
    cma_operation_runner::fenced_timeout::PhaseBError<std::time::Duration, tokio::time::Instant>;

#[cfg(test)]
mod tests {
    use super::{confirmed_transition, Confirmed};
    use cma_core_store::guarded::TransitionOutcome;

    #[test]
    fn guarded_transition_confirmation_preserves_each_store_outcome() {
        assert_eq!(
            confirmed_transition(TransitionOutcome::Applied),
            Confirmed::Applied(())
        );
        assert_eq!(
            confirmed_transition(TransitionOutcome::StaleFence),
            Confirmed::StaleFence
        );
        assert_eq!(
            confirmed_transition(TransitionOutcome::Superseded),
            Confirmed::Superseded
        );
    }
}
