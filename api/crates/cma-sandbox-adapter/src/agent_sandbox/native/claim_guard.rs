//! Layer 3 readiness sources and port errors for the native Claim guard.

use super::{model, AgentSandboxClient, PodBinding};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::{AdapterError, Result};
use crate::claim_readiness::{self, Sample};
#[cfg(test)]
use crate::claim_readiness::ClaimReadinessError;
use crate::claim_readiness_policy::{create_readiness_route, CreateReadinessRoute};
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

// formal: blocked — Forward the observer and its Layer 3 result to the task-scoped Home wait. | Tokio task-local readiness observation | Preserve the original observation and typed result. | agent_sandbox::claim_guard::tests::initial_home_recheck_preserves_restart_history_and_lease_deadline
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

    // formal: blocked — Route the actual guard flag and reflector presence through create_readiness_route. | Kubernetes Watch or GET and typed Layer 3 errors | Run the selected wait with its original budget and member and Pod ownership checks. | agent_sandbox::pool::claim_guard_tests::create_binding_checks_the_same_owned_pod_before_assignment_delivery
    pub(crate) async fn wait_ready_for_create(
        &self,
        runtime: &RuntimeHandle,
    ) -> Result<(DynamicObject, Pod, PodBinding)> {
        match create_readiness_route(self.config.native_claim_guard_enabled, self.has_reflector()) {
            CreateReadinessRoute::Ordinary => {
                self.wait_ready_objects(runtime, Duration::from_secs(180))
                    .await
            }
            CreateReadinessRoute::GuardedWatch => self.watch_ready_for_create(runtime).await,
            CreateReadinessRoute::GuardedGet => {
                claim_readiness::wait_with_recheck("bind", None, || async {
                    let (name, _) = model::parse_handle(runtime)?;
                    let (member, pod) = tokio::join!(self.get(runtime), self.pods.get_opt(name));
                    let member =
                        member?.ok_or_else(|| super::unavailable("Sandbox no longer exists"))?;
                    if member.name_any() != name {
                        return Err(super::rejected("guarded Sandbox name changed"));
                    }
                    let pod = self.owned_pod_from_opt(&member, pod.map_err(super::api_error)?)?;
                    sample(&member, &pod)
                })
                .await
            }
        }
    }
}

#[cfg(test)]
use claim_readiness::wait_with_recheck;
#[cfg(test)]
#[path = "claim_guard/tests.rs"]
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
