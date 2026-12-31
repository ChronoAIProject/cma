use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::PhaseBError;
use layer2_core::sandbox::store::{
    sandbox_content_matches, Page, PageRequest, SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxModelError};
use layer3_adapter::AdapterError;

use super::super::authority_rules::lifecycle_roster_fits;
use super::support_rules::{
    lifecycle_roster_lineage, retained_provider_failure, retained_scope_failure,
    retained_store_failure, RetainedFailure, RetainedProviderFailure, RetainedStoreFailure,
    RosterEntry,
};

type RetainedPhaseError = PhaseBError<Duration, tokio::time::Instant>;

// formal: blocked — Read the exact Store roster in page order before checking the whole lineage. | SandboxLifecycleStore, PageRequest and Vec | lifecycle_roster_fits, lifecycle_roster_lineage | lifecycle_support::retained_roster_checks_every_original_identity
pub async fn lifecycle_agents<Read: Future<Output = Result<Page<Agent>, SandboxStoreError>>>(
    sandbox: &Sandbox,
    mut next_page: impl FnMut(PageRequest) -> Read,
) -> Result<Vec<Agent>, SandboxStoreError> {
    let mut agents = Vec::new();
    let mut cursor = None;
    loop {
        let request = PageRequest::new(200, cursor).map_err(|_| SandboxStoreError::InvalidPage)?;
        let page = next_page(request).await?;
        agents.extend(page.items);
        if !lifecycle_roster_fits(agents.len(), MAX_SANDBOX_LIFECYCLE_AGENTS) {
            return Err(SandboxStoreError::Corrupt(
                "sandbox has too many lifecycle agents".into(),
            ));
        }
        let Some(next) = page.next else {
            break;
        };
        cursor = Some(next);
    }
    let roster = agents
        .iter()
        .map(|agent| RosterEntry {
            sandbox: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
        })
        .collect::<Vec<_>>();
    if !lifecycle_roster_lineage(&roster, sandbox.id.as_str(), sandbox.owner.as_str()) {
        return Err(SandboxStoreError::Corrupt(
            "sandbox lifecycle agent lineage is inconsistent".into(),
        ));
    }
    Ok(agents)
}

// formal: blocked — Compare the original optional Store read using its existing renewal-aware content rule. | SandboxStore and sandbox_content_matches | sandbox_content_matches | lifecycle_support::snapshot_read_preserves_the_original_presence_and_store_error
pub async fn lifecycle_state_matches(
    expected: &Sandbox,
    actual: impl Future<Output = Result<Option<Sandbox>, SandboxStoreError>>,
) -> Result<bool, SandboxStoreError> {
    let actual = actual.await?;
    Ok(sandbox_content_matches(actual.as_ref(), expected))
}

// formal: no decision — Preserve the model error's exact display text.
pub fn model_error(error: SandboxModelError) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

#[derive(Debug, thiserror::Error)]
pub enum RetainedEffectError {
    #[error("retained operation lost custody")]
    CustodyLost,
    #[error(transparent)]
    Adapter(#[from] AdapterError),
}

impl RetainedEffectError {
    // formal: blocked — Preserve a custody refusal or classify its exact adapter error. | AdapterError and Duration | retained_provider_failure | lifecycle_support::retained_provider_errors_keep_exact_retry_and_custody
    pub fn phase_b(self) -> RetainedPhaseError {
        match self {
            Self::CustodyLost => PhaseBError::CustodyLost,
            Self::Adapter(error) => retained_phase_b_error(error),
        }
    }
}

// formal: blocked — Apply the route to the original Store error and forward the same diagnostic. | SandboxStoreError and AdapterError | retained_store_failure | lifecycle_support::retained_store_and_scope_errors_keep_their_diagnostics
pub fn retained_store_error(error: SandboxStoreError) -> RetainedEffectError {
    use SandboxStoreError::*;
    let observed = match error {
        SandboxStoreError::Conflict => RetainedStoreFailure::Conflict,
        SandboxStoreError::NotFound => RetainedStoreFailure::Missing,
        SandboxStoreError::Unavailable(message) => RetainedStoreFailure::Unavailable(message),
        other @ (AccountDeletionInProgress
        | Budget(_)
        | AdmissionPaused
        | SessionCapacityUnavailable
        | TransactionCleanupCapacityExhausted
        | Duplicate
        | AuthorityEnded
        | CheckpointInProgress
        | LifecycleBusy { .. }
        | SequenceConflict
        | CaptureAdvanced
        | CommandOutputMismatch
        | AgentLogCapacityExceeded
        | LimitReached { .. }
        | GlobalCapacityReached
        | SandboxNotReady
        | RetainedRuntimeUnverified
        | WorkspaceRemovalSandboxPaused
        | WorkspaceNameConflict
        | WorkspaceLimitReached { .. }
        | WorkspaceHasLiveAgents
        | WorkspaceOriginConflict
        | WorkspaceRecoveryConflict
        | SandboxOriginConflict
        | WorkspaceNotReady
        | AgentLimitReached { .. }
        | FirstMessageAttributionInvalid
        | AgentCreationConflict
        | InvalidPage
        | InvalidTransaction(_)
        | AgentMessageUpdateUnpublished(_)
        | Corrupt(_)) => RetainedStoreFailure::Other(other.to_string()),
    };
    retained_effect(retained_store_failure(observed))
}

// formal: blocked — Convert the proved Phase B route to the original adapter errors. | AdapterError, Duration and tokio Instant | retained_scope_failure | lifecycle_support::retained_store_and_scope_errors_keep_their_diagnostics
pub fn retained_scope_error(error: RetainedPhaseError) -> RetainedEffectError {
    retained_effect(retained_scope_failure(error))
}

// formal: blocked — Construct the original foreign errors and preserve their diagnostic text. | AdapterError and SandboxStoreError | retained_store_failure, retained_scope_failure | lifecycle_support::retained_store_and_scope_errors_keep_their_diagnostics
fn retained_effect(text: RetainedFailure<impl Into<String>>) -> RetainedEffectError {
    match text {
        RetainedFailure::CustodyLost => RetainedEffectError::CustodyLost,
        RetainedFailure::Unavailable(message) => AdapterError::Unavailable(message.into()).into(),
        RetainedFailure::Refused(message) => AdapterError::Rejected(message.into()).into(),
        RetainedFailure::RetainedRuntimeUnverified => {
            AdapterError::Rejected(SandboxStoreError::RetainedRuntimeUnverified.to_string()).into()
        }
    }
}

// formal: blocked — Project the foreign adapter error and attach the exact proved retry delay. | AdapterError and Duration | retained_provider_failure | lifecycle_support::retained_provider_errors_keep_exact_retry_and_custody
pub fn retained_phase_b_error(error: AdapterError) -> RetainedPhaseError {
    let observed = match error {
        AdapterError::StaleFence { .. } => RetainedProviderFailure::StaleFence,
        AdapterError::Unavailable(_) => RetainedProviderFailure::Unavailable,
        AdapterError::InputAuthorityUnavailable(_) => {
            RetainedProviderFailure::InputAuthorityUnavailable
        }
        AdapterError::NativeClaimNotReady(_) => RetainedProviderFailure::NativeClaimNotReady,
        AdapterError::TransactionCleanupCapacityExhausted => {
            RetainedProviderFailure::TransactionCleanupCapacityExhausted
        }
        AdapterError::PromptNotWritten(_)
        | AdapterError::Unsupported(_)
        | AdapterError::AccessRevoked
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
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
        | AdapterError::RuntimeCapacity(_)
        | AdapterError::RuntimeContractMismatch(_)
        | AdapterError::RuntimeTargetStartupExited(_) => RetainedProviderFailure::Other,
    };
    match retained_provider_failure(observed) {
        PhaseBError::CustodyLost => PhaseBError::CustodyLost,
        PhaseBError::RetryAfter(seconds) => PhaseBError::RetryAfter(Duration::from_secs(seconds)),
        _ => PhaseBError::Fatal,
    }
}
