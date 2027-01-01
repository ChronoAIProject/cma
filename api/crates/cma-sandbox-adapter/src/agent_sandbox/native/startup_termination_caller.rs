//! Typed Layer 3 owner and lifecycle ports for native startup observations.
use crate::startup_termination::{self, ColdStartup};
use kube::{api::DynamicObject, ResourceExt};

use super::{model, AgentSandboxClient, NativePoolClaim, PodBinding};
use crate::startup_termination::{StartupHistory, StartupTermination};
use cma_sandbox_contract::error::RuntimeStartupFailure;

pub(super) use crate::startup_termination::termination;
pub(crate) use crate::startup_termination::{
    startup_boot_identity, startup_incarnation,
};

impl AgentSandboxClient {
    // formal: no decision — Read the original switch from the typed configuration.
    pub(crate) fn runtime_startup_breaker_enabled(&self) -> bool {
        self.config.runtime_startup_breaker_enabled
    }

    // formal: blocked — Project the exact owned Pod's previous termination. | Adapter named Pod read | Preserve absent authority versus a valid sample without termination. | agent_sandbox::pool::backend_tests::assignment_cache::startup_breaker_tests::evidence::startup_breaker_failed_evidence_get_cannot_reject_delivery_or_change_count
    pub(crate) async fn startup_termination(
        &self,
        expected: &PodBinding,
    ) -> Option<Option<StartupTermination>> {
        Some(termination(&self.owned_startup_pod(expected).await?))
    }

    // formal: blocked — Project startup history from the same verified Pod and binding. | Adapter named Pod read | Preserve original current or missing observations. | agent_sandbox::pool::backend_tests::assignment_cache::startup_breaker_tests::recovery::retained_cold_adoption_ignores_incomplete_or_nonqualifying_history
    pub(crate) async fn startup_history(&self, expected: &PodBinding) -> Option<StartupHistory> {
        startup_termination::startup_history(&self.owned_startup_pod(expected).await?, expected)
    }

    // formal: blocked — Keep the original typed Sandbox ownership callback. | Adapter named Pod read | Forward the live retained Pod name and UID and original Sandbox ownership. | agent_sandbox::pool::backend_tests::assignment_cache::startup_breaker_tests::evidence::startup_breaker_mismatched_evidence_identity_cannot_reject_delivery_or_change_count
    async fn owned_startup_pod(
        &self,
        expected: &PodBinding,
    ) -> Option<k8s_openapi::api::core::v1::Pod> {
        startup_termination::read_owned_startup_pod(
            &self.pods,
            &expected.pod_name,
            &expected.pod_uid,
            |pod| {
                model::owned_pod(
                    pod,
                    &self.config,
                    &expected.sandbox_name,
                    &expected.sandbox_uid,
                )
            },
        )
        .await
    }

    // formal: blocked — Supply the original cold Claim, member and current owner checks. | Layer 3 receipts and Adapter provider observation | Keep the readiness budget and fixed failure count threshold, and retain the same typed failure. | agent_sandbox::pool::native_admission_read_tests::pre_bind_exit_two_exhausts_the_budget_on_the_third_start
    pub(super) async fn pre_bind_startup_failure(
        &self,
        claim: &NativePoolClaim,
        member: &DynamicObject,
    ) -> Option<RuntimeStartupFailure> {
        let observed = startup_termination::pre_bind_startup_failure(
            &self.pods,
            ColdStartup {
                claim_name: &claim.name,
                member,
                budget: super::claim_guard::BUDGET,
                start_limit: RuntimeStartupFailure::START_LIMIT,
            },
            || self.pools.member_owned(member, claim).is_ok(),
            self.pools.claim_creation_timestamp(claim),
            |pod| self.owned_pod_from_opt(member, pod).ok(),
            |pod, name, uid| model::owned_pod(pod, &self.config, name, uid),
        )
        .await?;
        Some(RuntimeStartupFailure::new(
            observed.class,
            observed.consecutive,
        ))
    }

    // formal: blocked — Observe a replacement boot using the original typed readiness checks. | Adapter optional Pod read and Layer 3 binding | Keep the qualified boot and only the same admitted binding. | agent_sandbox::pool::backend_tests::assignment_cache::startup_breaker_tests::startup_breaker_replacement_boot_allows_immediate_delivery
    pub(crate) async fn startup_boot(
        &self,
        object: &DynamicObject,
    ) -> Option<(String, Option<PodBinding>)> {
        startup_termination::startup_boot(
            &self.pods,
            object,
            |pod| self.owned_pod_from_opt(object, pod).ok(),
            || model::ready(object),
            |pod| model::pod_binding(object, pod).ok(),
        )
        .await
    }

    // formal: blocked — Resolve the original Sandbox before obtaining waiting evidence. | Layer 3 runtime authority and Adapter optional Pod read | Preserve the provider's exact boot and last termination. | agent_sandbox::pool::backend_tests::assignment_cache::startup_breaker_tests::extended::wait_ready_crash_loop_feeds_termination_into_startup_breaker_and_opens_hold
    pub(crate) async fn startup_waiting_evidence(
        &self,
        runtime: &cma_runtime_wire::runtime::RuntimeHandle,
    ) -> Option<(String, Option<StartupTermination>)> {
        let object = self.get(runtime).await.ok()??;
        startup_termination::startup_waiting_evidence(&self.pods, &object.name_any(), |pod| {
            self.owned_pod_from_opt(&object, pod).ok()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_contract::error::RuntimeStartupFailureClass;
    use k8s_openapi::api::core::v1::Pod;
    use serde_json::json;

    #[test]
    fn startup_termination_keeps_raw_container_identity_and_only_fixed_classes() {
        for (reason, signal, exit, class, failed) in [
            (
                "Error",
                0,
                2,
                RuntimeStartupFailureClass::ExitedBeforeServing,
                true,
            ),
            (
                "OOMKilled",
                0,
                0,
                RuntimeStartupFailureClass::OutOfMemory,
                true,
            ),
            (
                "Error",
                9,
                137,
                RuntimeStartupFailureClass::Terminated,
                true,
            ),
            (
                "Completed",
                0,
                0,
                RuntimeStartupFailureClass::ExitedBeforeServing,
                false,
            ),
        ] {
            let id = format!("containerd://{}", "a".repeat(64));
            let pod: Pod = serde_json::from_value(json!({"status":{"containerStatuses":[{
                "name":"runtime","image":"runtime","imageID":"image","ready":false,"restartCount":7,
                "containerID":id,"state":{"waiting":{"reason":"CrashLoopBackOff"}},
                "lastState":{"terminated":{"containerID":id,"exitCode":exit,"reason":reason,"signal":signal,
                    "startedAt":"2026-11-17T00:00:00Z","finishedAt":"2026-11-17T00:00:02Z"}}
            }]}})).unwrap();
            let evidence = termination(&pod).unwrap();
            assert_eq!(evidence.process, id);
            assert_eq!(evidence.class, class);
            assert_eq!(evidence.failed, failed);
        }
        assert!(termination(&Pod::default()).is_none());
    }
}
