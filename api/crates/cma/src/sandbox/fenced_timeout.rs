//! Application binding for the fenced operation driver.

use cma_am_mongo_primitives::guarded::TransitionOutcome;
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

/// Report a guarded transition as the confirmation of its operation.
pub(crate) fn confirmed_transition(outcome: TransitionOutcome) -> Confirmed<()> {
    match outcome {
        TransitionOutcome::Applied => Confirmed::Applied(()),
        TransitionOutcome::StaleFence => Confirmed::StaleFence,
        TransitionOutcome::Superseded => Confirmed::Superseded,
    }
}
