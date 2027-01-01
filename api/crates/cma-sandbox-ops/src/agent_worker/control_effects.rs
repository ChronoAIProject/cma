//! Run the original numbered Stop and Delete provider effects within their admitted budget.

use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeletePurgeFailure, restart_agent_rules::RestartProviderError,
    stop_agent_rules::StopDispatch,
};
use layer3_adapter::AdapterError;

use super::control_effect_rules::{timed_delete_reply, timed_stop_reply};

// formal: blocked — Observe the real AdapterError tag and preserve its retry payload. | control_effects::numbered_stop_delete_preserve_provider_replies
pub fn control_effect_refusal(error: AdapterError) -> RestartProviderError<AdapterError> {
    match error {
        AdapterError::StaleFence { .. } => RestartProviderError::StaleFence,
        AdapterError::AccessRevoked => RestartProviderError::AccessRevoked,
        AdapterError::PromptNotWritten(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::Unavailable(_)
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::Rejected(_)
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::RuntimeLedgerHold(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::AtCapacity(_)
        | AdapterError::TransactionCleanupCapacityExhausted
        | AdapterError::RuntimeCapacity(_)
        | AdapterError::Unsupported(_)
        | AdapterError::RuntimeContractMismatch(_)
        | AdapterError::RuntimeTargetStartupExited(_) => RestartProviderError::Other(error),
    }
}

// formal: blocked — Race custody loss first, then classify the original timed Stop reply. | Tokio select and timeout, Adapter future | timed_stop_reply | control_effects::numbered_stop_delete_preserve_provider_replies
pub async fn dispatch_timed_agent_stop<R, Loss>(
    timeout: Duration,
    custody_loss: impl Future<Output = Loss>,
    reply: impl Future<Output = Result<R, AdapterError>>,
) -> StopDispatch<R, AdapterError> {
    let observed = tokio::select! {
        biased;
        _ = custody_loss => return StopDispatch::CustodyLost,
        reply = tokio::time::timeout(timeout, reply) => reply,
    };
    StopDispatch::Reply(timed_stop_reply(
        observed
            .ok()
            .map(|reply| reply.map_err(control_effect_refusal)),
    ))
}

// formal: blocked — Await one timed purge of the original numbered slot and classify the same result. | Tokio timeout and Adapter future | timed_delete_reply | control_effects::numbered_stop_delete_preserve_provider_replies
pub async fn dispatch_timed_agent_delete<R>(
    timeout: Duration,
    reply: impl Future<Output = Result<R, AdapterError>>,
) -> Result<Option<R>, DeletePurgeFailure<AdapterError>> {
    let observed = tokio::time::timeout(timeout, reply).await;
    timed_delete_reply(
        observed
            .ok()
            .map(|reply| reply.map_err(control_effect_refusal)),
    )
}
