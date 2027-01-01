//! Verify an unowned Ready reservation while the worker holds its original claim.

use super::{hierarchy, verify_runtime, PreparationAuthority};
use cma_pools::ready_probe_policy::{ReadyProbeErrorKind, ReadyProbeStage};
use cma_pools::{retry_prepared_ready_probe, ReadyProbeReport};
use layer2_core::sandbox::WarmSandbox;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
use layer3_adapter::{AdapterError, Result, SandboxAdapter, SandboxSpec};

// formal: blocked — Supply the original runtime and session probes, warnings and terminal transport release. | Layer 3 AdapterError and Tokio timer | retry_prepared_ready_probe keeps the exact retry choice and reported stage. | sandbox::worker_tests::native_prepared_health_tests::retry_tests::native_prepared_ready_retry_checks_both_stages_and_redacts_adapter_details
pub(super) async fn verify(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    spec: &SandboxSpec,
    authority: PreparationAuthority<'_>,
) -> Result<bool> {
    let mut input = (adapter, record, spec, authority);
    let result = retry_prepared_ready_probe(
        &mut input,
        |input, stage| Box::pin(probe(input.0, input.1, input.2, input.3, stage)),
        classify,
        |stage, attempt, event| match event {
            ReadyProbeReport::Failed { error, retrying } => {
                report(record, stage, attempt, category(error), retrying);
            }
            ReadyProbeReport::TimedOut => {
                report(record, stage, attempt, "verification_timeout", false);
            }
        },
        || AdapterError::Unavailable("native prepared verification retry timed out".into()),
    )
    .await;
    super::release_idle_transport(adapter, record).await;
    result
}

// formal: blocked — Verify the session only after the same runtime probe succeeds. | Layer 3 runtime handle and async adapter | A missing runtime returns false. Runtime errors remain at the Runtime stage. The original handle and authority reach the Session check. | sandbox::worker_tests::native_prepared_health_tests::retry_tests::native_prepared_ready_retry_uses_one_deadline_for_runtime_and_session
async fn probe(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
    spec: &SandboxSpec,
    authority: PreparationAuthority<'_>,
    stage: &mut ReadyProbeStage,
) -> Result<bool> {
    *stage = ReadyProbeStage::Runtime;
    let Some(handle) = verify_runtime(adapter, record, spec).await? else {
        return Ok(false);
    };
    *stage = ReadyProbeStage::Session;
    hierarchy::verify_session(adapter, record, &handle, authority).await?;
    Ok(true)
}

// formal: blocked — Classify the actual provider error before deciding whether to retry. | Layer 3 AdapterError | Unavailable is temporary, the two waiting claim reasons apply only at Runtime, and other provider errors are terminal. | sandbox::worker_tests::native_prepared_health_tests::retry_tests::native_prepared_ready_retry_retires_on_second_inconclusive_or_first_refusal
fn classify(error: &AdapterError) -> ReadyProbeErrorKind {
    match error {
        AdapterError::Unavailable(_) => ReadyProbeErrorKind::Unavailable,
        AdapterError::NativeClaimNotReady(
            NativeClaimGuardReason::Pending | NativeClaimGuardReason::TimedOut,
        ) => ReadyProbeErrorKind::ClaimWaiting,
        _ => ReadyProbeErrorKind::Refused,
    }
}

// formal: blocked — Emit only the exact stage and stable error category. | tracing and the Layer 3 error domain | The supplied stage and retry flag keep their original labels and payloads remain redacted. | sandbox::worker_tests::native_prepared_health_tests::retry_tests::native_prepared_ready_retry_checks_both_stages_and_redacts_adapter_details
fn report(
    record: &WarmSandbox,
    stage: ReadyProbeStage,
    attempt: u8,
    error_category: &'static str,
    retrying: bool,
) {
    let stage = match stage {
        ReadyProbeStage::Runtime => "verify_runtime",
        ReadyProbeStage::Session => "verify_session",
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
