//! Layer 3 readiness sources and port errors for the native Claim guard.

use super::{model, AgentSandboxClient, PodBinding};
use crate::{AdapterError, Result, RuntimeHandle};
use cma_sandbox_adapter::claim_readiness::{self, ClaimReadinessError, Sample};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
use std::{future::Future, time::Duration};
#[cfg(test)]
use tokio::time::Instant;

#[cfg(test)]
use claim_readiness::scheduling_classes;
pub(super) use claim_readiness::{
    pending_schedule, terminal_waiting_reason, unschedulable_condition, validated_binding, BUDGET,
};
pub use claim_readiness::{with_initial_native_home_readiness_recheck, NativeClaimGuardReason};
#[cfg(test)]
use claim_readiness::{HOME_RECHECK_BUDGET, POLL};

impl ClaimReadinessError for AdapterError {
    // formal: no decision — Wrap the original readiness reason in the port error.
    fn refused(reason: NativeClaimGuardReason) -> Self {
        AdapterError::NativeClaimNotReady(reason)
    }

    // formal: blocked — Extract only an existing typed readiness refusal. | Layer 3 AdapterError variants | Preserve each original reason. No other provider error has a readiness reason. | claim_readiness_keeps_original_error_categories
    fn reason(&self) -> Option<NativeClaimGuardReason> {
        match self {
            AdapterError::NativeClaimNotReady(reason) => Some(*reason),
            _ => None,
        }
    }

    // formal: no decision — Carry the exact rejection message into the existing error.
    fn rejected(message: &'static str) -> Self {
        super::rejected(message)
    }

    // formal: blocked — Classify the existing provider unavailable outcome. | Layer 3 AdapterError variants | Preserve the original match used by the initial poll and bounded recheck. | claim_readiness_keeps_original_error_categories
    fn unavailable(&self) -> bool {
        matches!(self, AdapterError::Unavailable(_))
    }

    // formal: blocked — Classify the existing provider capacity refusal. | Layer 3 AdapterError variants | Preserve the original recheck-only capacity handling. | claim_readiness_keeps_original_error_categories
    fn at_capacity(&self) -> bool {
        matches!(self, AdapterError::AtCapacity(_))
    }
}

// formal: core — Keep the Layer 3 error type through the original task-scoped Home readiness wait. | cma_sandbox_adapter::claim_readiness::wait_home
pub(super) async fn wait_home<F, Fut>(observe: F) -> Result<PodBinding>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Sample>>,
{
    claim_readiness::wait_home(observe).await
}

// formal: blocked — Pass the original member and Pod to the readiness sampler. | Kubernetes observations and the Layer 3 binding callback | Keep the exact provider result and typed refusal. | agent_sandbox::claim_guard::tests::pending_readiness_and_stalled_api_read_are_bounded
pub(super) fn sample(member: &DynamicObject, pod: &Pod) -> Result<Sample> {
    claim_readiness::sample(member, pod, model::ready, model::pod_binding)
}

// formal: blocked — Run the same bounded read with the last validated readiness observation. | Tokio time and existing Layer 3 provider result | Forward the read and preserve Pending and TimedOut distinctions. | agent_sandbox::claim_guard::tests::pending_readiness_and_stalled_api_read_are_bounded
pub(super) async fn bounded<T>(
    stage: &'static str,
    readiness: &super::NativeReadinessObservation,
    observe: impl Future<Output = Result<T>>,
) -> Result<T> {
    claim_readiness::bounded(stage, &readiness.0, observe).await
}

impl AgentSandboxClient {
    // formal: no decision — Return the existing guard switch.
    pub(crate) fn native_claim_guard_enabled(&self) -> bool {
        self.config.native_claim_guard_enabled
    }

    // formal: blocked — Read readiness for the same owned runtime. | Kubernetes Watch or GET and typed Layer 3 errors | Keep the guard switch, original route order and owned Pod and member lookup. | agent_sandbox::pool::watch_read_tests::reflector_mode_adopts_with_named_reads_and_watches_for_pod_readiness
    pub(crate) async fn wait_ready_for_create(
        &self,
        runtime: &RuntimeHandle,
    ) -> Result<(DynamicObject, Pod, PodBinding)> {
        if !self.config.native_claim_guard_enabled {
            return self
                .wait_ready_objects(runtime, Duration::from_secs(180))
                .await;
        }
        if self.has_reflector() {
            return self.watch_ready_for_create(runtime).await;
        }
        claim_readiness::wait_with_recheck("bind", None, || async {
            let (name, _) = model::parse_handle(runtime)?;
            let (member, pod) = tokio::join!(self.get(runtime), self.pods.get_opt(name));
            let member = member?.ok_or_else(|| super::unavailable("Sandbox no longer exists"))?;
            if member.name_any() != name {
                return Err(super::rejected("guarded Sandbox name changed"));
            }
            let pod = self.owned_pod_from_opt(&member, pod.map_err(super::api_error)?)?;
            sample(&member, &pod)
        })
        .await
    }
}

#[cfg(test)]
use claim_readiness::wait_with_recheck;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn claim_readiness_keeps_original_error_categories() {
    for reason in [
        NativeClaimGuardReason::Pending,
        NativeClaimGuardReason::TimedOut,
        NativeClaimGuardReason::Unschedulable,
        NativeClaimGuardReason::CrashLoop,
        NativeClaimGuardReason::ContainerBlocked,
        NativeClaimGuardReason::Restarting,
        NativeClaimGuardReason::Inactive,
    ] {
        let error = AdapterError::NativeClaimNotReady(reason);
        assert_eq!(ClaimReadinessError::reason(&error), Some(reason));
        assert_eq!(
            <AdapterError as ClaimReadinessError>::refused(reason),
            error
        );
        assert!(!ClaimReadinessError::unavailable(&error));
        assert!(!ClaimReadinessError::at_capacity(&error));
    }
    for (error, unavailable, capacity) in [
        (
            AdapterError::Unavailable("unavailable fixture".into()),
            true,
            false,
        ),
        (
            AdapterError::AtCapacity("capacity fixture".into()),
            false,
            true,
        ),
        (
            AdapterError::Rejected("refused fixture".into()),
            false,
            false,
        ),
        (AdapterError::StaleFence { current_fence: 42 }, false, false),
        (
            AdapterError::NativePoolDefinitionAbsent {
                pool: true,
                template: false,
            },
            false,
            false,
        ),
    ] {
        assert!(ClaimReadinessError::reason(&error).is_none());
        assert_eq!(ClaimReadinessError::unavailable(&error), unavailable);
        assert_eq!(ClaimReadinessError::at_capacity(&error), capacity);
    }
    assert_eq!(
        <AdapterError as ClaimReadinessError>::rejected("verbatim fixture"),
        AdapterError::Rejected("verbatim fixture".into())
    );
}
