//! Layer 3 authority and provider bindings for initial relay readiness.
use super::{rejected, AgentSandboxClient, PodBinding};
use crate::{provider_model::ProviderSandboxRequest, HomeVolumeAttachment};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::{AdapterError, Result};
use crate::relay_readiness_retry::{retry_status, RelayTraceIdentity};
use crate::relay_readiness_retry_policy::{
    relay_bind_scope, relay_prepare_binding, relay_retained_text, RelayErrorKind,
};
use std::{future::Future, sync::Arc};
use tokio::time::Instant;

pub(crate) use crate::relay_readiness_retry::{
    clear_marker, marker_failed, marker_invalid, marker_ready,
};

struct InitialStatus {
    home: HomeVolumeAttachment,
    work_deadline: Box<dyn Fn() -> Result<Option<Instant>> + Send + Sync>,
}

struct Binding {
    runtime: RuntimeHandle,
    pod: PodBinding,
    request: ProviderSandboxRequest,
    initial: Arc<InitialStatus>,
    generation: u64,
    request_digest: String,
}

tokio::task_local! {
    static INITIAL_STATUS: Arc<InitialStatus>;
    static BINDING: Arc<Binding>;
}

/// Scope this policy to the first status exchange following native provisioning.
// formal: no decision — Store the original Home and deadline callback for this status future.
pub async fn with_initial_relay_readiness_retry<T>(
    home: HomeVolumeAttachment,
    work_deadline: impl Fn() -> Result<Option<Instant>> + Send + Sync + 'static,
    status: impl Future<Output = Result<T>>,
) -> Result<T> {
    INITIAL_STATUS
        .scope(
            Arc::new(InitialStatus {
                home,
                work_deadline: Box::new(work_deadline),
            }),
            status,
        )
        .await
}

// formal: blocked — Keep the typed Layer 3 authority and lazy Home identity check. | Tokio task-local, provider request and Home receipt | Scope the original binding only when initial status is enabled and current owner authority is absent. | relay_readiness_retry_refuses_changed_binding_and_invalid_marker
pub(crate) async fn bind<T>(
    runtime: &RuntimeHandle,
    pod: &PodBinding,
    request: &ProviderSandboxRequest,
    generation: u64,
    request_digest: &str,
    status: impl Future<Output = Result<T>>,
) -> Result<T> {
    let initial = INITIAL_STATUS.try_with(Arc::clone).ok();
    let owner_present = initial.is_some() && crate::owner_protocol::current_authority().is_some();
    let Some(initial) = relay_bind_scope(initial, owner_present) else {
        return status.await;
    };
    let home_identity = initial.home.identity()?;
    if !relay_retained_text(
        request
            .metadata
            .get("cma/home-identity")
            .map(String::as_str),
        &home_identity,
    ) {
        return Err(rejected("native relay differs from its initial home"));
    }
    BINDING
        .scope(
            Arc::new(Binding {
                runtime: runtime.clone(),
                pod: pod.clone(),
                request: request.clone(),
                initial,
                generation,
                request_digest: request_digest.into(),
            }),
            status,
        )
        .await
}

// formal: core — Compare the actual retained runtime before exposing its Pod. | cma_sandbox_adapter::relay_readiness_retry_policy::relay_retained_text
pub(crate) fn acknowledged_pod(runtime: &RuntimeHandle) -> Option<PodBinding> {
    BINDING
        .try_with(|binding| {
            relay_retained_text(Some(&runtime.0), &binding.runtime.0).then(|| binding.pod.clone())
        })
        .ok()
        .flatten()
}

// formal: blocked — Re-read the original deadline around the actual native proof and exact Pod comparison. | Layer 3 native runtime proof and typed PodBinding | Refuse changed bindings before the second deadline read. | relay_readiness_retry_refuses_changed_binding_and_invalid_marker
pub(crate) async fn verify_reconnect(client: &AgentSandboxClient) -> Result<()> {
    let binding = BINDING.with(Arc::clone);
    (binding.initial.work_deadline)()?;
    let proof = client
        .native_runtime_proof(&binding.runtime, &binding.request, &binding.initial.home)
        .await?;
    if proof.pod() != &binding.pod {
        return Err(rejected("native relay binding changed before retry"));
    }
    (binding.initial.work_deadline)()?;
    Ok(())
}

// formal: blocked — Pass the original retained binding and effects to Adapter retry. | Tokio task-local, typed PodBinding and original provider callbacks | Open once without a binding, otherwise compare the retained identity before invoking the retry driver. | relay_readiness_retry_recovers_same_binding_with_one_status_request
pub(crate) async fn prepare<T, F>(
    runtime: &RuntimeHandle,
    pod: &PodBinding,
    request_digest: Option<&str>,
    mut open: impl FnMut(bool) -> F,
) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let Ok(binding) = BINDING.try_with(Arc::clone) else {
        return open(false).await;
    };
    if !relay_prepare_binding(
        &runtime.0,
        &binding.runtime.0,
        binding.pod == *pod,
        request_digest,
        &binding.request_digest,
    ) {
        return Err(rejected("native relay binding changed before opening"));
    }
    let trace = RelayTraceIdentity {
        sandbox_id: &binding.initial.home.request.sandbox_id,
        claim_uid: binding
            .initial
            .home
            .receipt
            .native_authority
            .as_deref()
            .map(|origin| origin.claim.uid.as_str()),
        pod_uid: &binding.pod.pod_uid,
        generation: binding.generation,
    };
    retry_status(
        trace,
        &*binding.initial.work_deadline,
        relay_error_kind,
        open,
    )
    .await
}

// formal: blocked — Project the original Layer 3 error variants into retry and trace categories. | Layer 3 AdapterError | Only Unavailable can retry. Rejected and RuntimeCapacity retain distinct trace labels. | relay_readiness_error_kind_preserves_existing_variants
pub(crate) fn relay_error_kind(error: &AdapterError) -> RelayErrorKind {
    match error {
        AdapterError::Unavailable(_) => RelayErrorKind::Unavailable,
        AdapterError::Rejected(_) => RelayErrorKind::Rejected,
        AdapterError::RuntimeCapacity(_) => RelayErrorKind::Capacity,
        AdapterError::PromptNotWritten(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::AccessRevoked
        | AdapterError::StaleFence { .. }
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::RuntimeLedgerHold(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::AtCapacity(_)
        | AdapterError::TransactionCleanupCapacityExhausted
        | AdapterError::Unsupported(_)
        | AdapterError::RuntimeContractMismatch(_)
        | AdapterError::RuntimeTargetStartupExited(_) => RelayErrorKind::Other,
    }
}

#[cfg(test)]
#[test]
fn relay_readiness_error_kind_preserves_existing_variants() {
    use cma_runtime_wire::runtime_failure::capacity::{
        RuntimeCapacityFailure, RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
    };

    assert!(matches!(
        relay_error_kind(&AdapterError::Unavailable("first provider result".into())),
        RelayErrorKind::Unavailable
    ));
    assert!(matches!(
        relay_error_kind(&AdapterError::Rejected("identity".into())),
        RelayErrorKind::Rejected
    ));
    assert!(matches!(
        relay_error_kind(&AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
            kind: RuntimeCapacityKind::Request,
            class: RuntimeWorkloadClass::Ordinary,
            reason: RuntimeCapacityReason::Exhausted,
        })),
        RelayErrorKind::Capacity
    ));
    let other = relay_other_error_examples();
    for error in other {
        assert!(
            matches!(relay_error_kind(&error), RelayErrorKind::Other),
            "{error:?}"
        );
    }
}

#[cfg(test)]
pub(crate) fn relay_other_error_examples() -> [AdapterError; 25] {
    use crate::agent_sandbox::native::NativeClaimGuardReason;
    use cma_sandbox_contract::error::{
        RuntimeContractMismatch, RuntimeStartupFailure, RuntimeStartupFailureClass,
        RuntimeTargetStartupExit,
    };
    use cma_sandbox_contract::error::{
        AgentSkillUpgradeRefusal, InitializeWorkspaceFailureEvidence,
    };

    [
        AdapterError::PromptNotWritten("prompt".into()),
        AdapterError::InputAuthorityUnavailable("authority".into()),
        AdapterError::DesktopStarting,
        AdapterError::DesktopFailed,
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
        AdapterError::InitializeWorkspaceDiscarded(InitializeWorkspaceFailureEvidence {
            rt_op_id: "a".repeat(64),
            workspace_id: "workspace-1".into(),
            name: "workspace".into(),
            authority_fence: 7,
            reason: "discarded".into(),
        }),
        AdapterError::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift,
        AdapterError::NativePoolBindingUidMismatch,
        AdapterError::NativePoolTargetWatermarkDrift,
        AdapterError::NativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim,
        AdapterError::NativePoolDrainAttachedMember,
        AdapterError::NativePoolDefinitionAbsent {
            pool: false,
            template: true,
        },
        AdapterError::AccessRevoked,
        AdapterError::StaleFence { current_fence: 7 },
        AdapterError::SkillUpgradeRefused(AgentSkillUpgradeRefusal::Modified),
        AdapterError::OperationIdentityConflict("operation".into()),
        AdapterError::RuntimeLedgerHold("ledger".into()),
        AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
            RuntimeStartupFailureClass::OutOfMemory,
            3,
        )),
        AdapterError::AtCapacity("unrelated capacity".into()),
        AdapterError::TransactionCleanupCapacityExhausted,
        AdapterError::Unsupported("unsupported".into()),
        AdapterError::RuntimeContractMismatch(RuntimeContractMismatch {
            image: "fixture".into(),
            expected: "3".into(),
            found: Some("2".into()),
        }),
        AdapterError::RuntimeTargetStartupExited(RuntimeTargetStartupExit {
            sandbox_uid: "sandbox".into(),
            pod_uid: "pod".into(),
            generation: 1,
            target_image: "fixture".into(),
            container_id: "container".into(),
            exit_code: 2,
            reason: None,
        }),
    ]
}
