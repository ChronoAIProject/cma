//! Verify an unowned Ready reservation while the worker holds its original claim.

use super::{hierarchy, verify_runtime, PreparationAuthority};
use layer2_core::sandbox::WarmSandbox;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
use layer3_adapter::{AdapterError, Result, SandboxAdapter, SandboxSpec};
use std::time::Duration;

const RETRY_DELAY: Duration = Duration::from_secs(5);
const RETRY_BUDGET: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
enum Stage {
    Runtime,
    Session,
}

pub(super) async fn verify(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    record: &WarmSandbox,
    spec: &SandboxSpec,
    authority: PreparationAuthority<'_>,
) -> Result<bool> {
    let result = verify_inner(adapter, record, spec, authority).await;
    super::release_idle_transport(adapter, record).await;
    result
}

async fn verify_inner(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    record: &WarmSandbox,
    spec: &SandboxSpec,
    authority: PreparationAuthority<'_>,
) -> Result<bool> {
    let mut stage = Stage::Runtime;
    let error = match probe(adapter, record, spec, authority, &mut stage).await {
        Ok(verified) => return Ok(verified),
        Err(error) => error,
    };
    let retrying = is_transient(stage, &error);
    report(record, stage, 1, category(&error), retrying);
    if !retrying {
        return Err(error);
    }

    // Keep admission fenced by the worker's lease until both checks complete.
    // The worker continues to renew the claim and owns the only publication.
    tokio::time::sleep(RETRY_DELAY).await;
    let result = tokio::time::timeout(
        RETRY_BUDGET,
        probe(adapter, record, spec, authority, &mut stage),
    )
    .await;
    match result {
        Ok(Ok(verified)) => Ok(verified),
        Ok(Err(error)) => {
            report(record, stage, 2, category(&error), false);
            Err(error)
        }
        Err(_) => {
            report(record, stage, 2, "verification_timeout", false);
            Err(AdapterError::Unavailable(
                "native prepared verification retry timed out".into(),
            ))
        }
    }
}

async fn probe(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    record: &WarmSandbox,
    spec: &SandboxSpec,
    authority: PreparationAuthority<'_>,
    stage: &mut Stage,
) -> Result<bool> {
    *stage = Stage::Runtime;
    let Some(handle) = verify_runtime(adapter, record, spec).await? else {
        return Ok(false);
    };
    *stage = Stage::Session;
    hierarchy::verify_session(adapter, record, &handle, authority).await?;
    Ok(true)
}

fn is_transient(stage: Stage, error: &AdapterError) -> bool {
    matches!(error, AdapterError::Unavailable(_))
        || matches!(
            (stage, error),
            (
                Stage::Runtime,
                AdapterError::NativeClaimNotReady(
                    NativeClaimGuardReason::Pending | NativeClaimGuardReason::TimedOut,
                ),
            )
        )
}

fn report(
    record: &WarmSandbox,
    stage: Stage,
    attempt: u8,
    error_category: &'static str,
    retrying: bool,
) {
    let stage = match stage {
        Stage::Runtime => "verify_runtime",
        Stage::Session => "verify_session",
    };
    tracing::warn!(
        sandbox_id = %record.id,
        stage,
        attempt,
        error_category,
        retrying,
        "native prepared Ready maintenance probe failed"
    );
}

// Adapter error payloads may carry provider output. Emit only stable variant names.
fn category(error: &AdapterError) -> &'static str {
    match error {
        AdapterError::PromptNotWritten(_) => "prompt_not_written",
        AdapterError::InputAuthorityUnavailable(_) => "input_authority_unavailable",
        AdapterError::Unavailable(_) => "unavailable",
        AdapterError::DesktopStarting => "desktop_starting",
        AdapterError::DesktopFailed => "desktop_failed",
        AdapterError::NativeClaimNotReady(_) => "native_claim_not_ready",
        AdapterError::Rejected(_) => "rejected",
        AdapterError::InitializeWorkspaceDiscarded(_) => "initialize_workspace_discarded",
        AdapterError::AdmittedSandboxSpecDrift => "admitted_sandbox_spec_drift",
        AdapterError::NativePoolTargetWatermarkDrift => "target_watermark_drift",
        AdapterError::NativePoolTargetSuperseded => "target_superseded",
        AdapterError::NativePoolDrainAttachedMember => "spare_drain_attached_member",
        AdapterError::NativePoolDrainUnrecordedClaim => "spare_drain_unrecorded_claim",
        AdapterError::NativePoolConfigurationDrift => "native_pool_configuration_drift",
        AdapterError::NativePoolBindingUidMismatch => "native_pool_binding_uid_mismatch",
        AdapterError::NativePoolDefinitionAbsent { .. } => "native_pool_definition_absent",
        AdapterError::AccessRevoked => "access_revoked",
        AdapterError::StaleFence { .. } => "stale_fence",
        AdapterError::SkillUpgradeRefused(_) => "skill_upgrade_refused",
        AdapterError::OperationIdentityConflict(_) => "operation_identity_conflict",
        AdapterError::RuntimeLedgerHold(_) => "runtime_ledger_hold",
        AdapterError::RuntimeStartupHold(_) => "runtime_startup_hold",
        AdapterError::AtCapacity(_) => "at_capacity",
        AdapterError::TransactionCleanupCapacityExhausted => {
            "transaction_cleanup_capacity_exhausted"
        }
        AdapterError::RuntimeCapacity(_) => "runtime_capacity",
        AdapterError::Unsupported(_) => "unsupported",
        AdapterError::RuntimeContractMismatch(_) => "runtime_contract_mismatch",
        AdapterError::RuntimeTargetStartupExited(_) => "runtime_target_startup_exited",
    }
}
