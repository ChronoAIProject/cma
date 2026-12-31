//! Exact owned Pod evidence for startup failure detection. Identities retain the
//! same unmodified containerID format used by model::pod_binding.
use super::{model, AgentSandboxClient, NativeClaimGuardReason, NativePoolClaim, PodBinding};
use crate::runtime_startup::{StartupHistory, StartupIncarnation, StartupTermination};
use crate::{AdapterError, RuntimeStartupFailure, RuntimeStartupFailureClass};
use k8s_openapi::api::core::v1::{ContainerStateTerminated, Pod};
use kube::{api::DynamicObject, ResourceExt};

pub(crate) fn startup_boot_identity(binding: &PodBinding) -> &str {
    &binding.pod_uid
}

pub(crate) fn startup_incarnation(binding: &PodBinding) -> Option<StartupIncarnation> {
    Some(StartupIncarnation {
        boot: binding.pod_uid.clone(),
        process: binding
            .runtime_container_id
            .clone()
            .filter(|id| !id.is_empty())?,
        restart: binding.runtime_restart_count?.try_into().ok()?,
    })
}

impl AgentSandboxClient {
    pub(crate) fn runtime_startup_breaker_enabled(&self) -> bool {
        self.config.runtime_startup_breaker_enabled
    }

    // Outer None means the optional read could not prove identity: leave the
    // breaker untouched. Some(None) is a valid read with no termination evidence.
    pub(crate) async fn startup_termination(
        &self,
        expected: &PodBinding,
    ) -> Option<Option<StartupTermination>> {
        Some(termination(&self.owned_startup_pod(expected).await?))
    }

    pub(crate) async fn startup_history(&self, expected: &PodBinding) -> Option<StartupHistory> {
        startup_history(&self.owned_startup_pod(expected).await?, expected)
    }

    async fn owned_startup_pod(&self, expected: &PodBinding) -> Option<Pod> {
        self.read_owned_startup_pod(
            &expected.pod_name,
            &expected.pod_uid,
            &expected.sandbox_name,
            &expected.sandbox_uid,
        )
        .await
    }

    async fn read_owned_startup_pod(
        &self,
        pod_name: &str,
        pod_uid: &str,
        sandbox_name: &str,
        sandbox_uid: &str,
    ) -> Option<Pod> {
        let pod = self.pods.get(pod_name).await.ok()?;
        if pod.name_any() != pod_name
            || pod.uid().as_deref() != Some(pod_uid)
            || !model::owned_pod(&pod, &self.config, sandbox_name, sandbox_uid)
        {
            return None;
        }
        Some(pod)
    }

    // formal: core — Classify the same live member and exact owned Pod after the existing startup-failure check. | cma_sandbox_adapter::running_member_ready_pending
    pub(super) async fn pre_bind_startup_observation(
        &self,
        claim: &NativePoolClaim,
        member: &DynamicObject,
    ) -> Option<AdapterError> {
        // Cold members use the Claim name. Adopted warm members retain their
        // pool-generated name, so their lifetime restart count has no baseline.
        let sandbox_name = member.metadata.name.as_deref()?;
        if sandbox_name != claim.name || self.pools.member_owned(member, claim).is_err() {
            return None;
        }
        let member_created = member.metadata.creation_timestamp.as_ref()?;
        let result = tokio::time::timeout(super::claim_guard::BUDGET, async {
            let claim_created = self.pools.claim_creation_timestamp(claim).await?;
            if member_created < &claim_created {
                return None;
            }
            let sandbox_uid = member
                .metadata
                .uid
                .as_deref()
                .filter(|uid| !uid.is_empty())?;
            let candidate = self.pods.get_opt(sandbox_name).await.ok()?;
            let candidate = self.owned_pod_from_opt(member, candidate).ok()?;
            let pod_name = candidate
                .metadata
                .name
                .as_deref()
                .filter(|name| !name.is_empty())?;
            let pod_uid = candidate
                .metadata
                .uid
                .as_deref()
                .filter(|uid| !uid.is_empty())?;
            // Read the captured UID again so a same-name replacement cannot
            // supply a terminal observation for the disproved incarnation.
            let pod = self
                .read_owned_startup_pod(pod_name, pod_uid, sandbox_name, sandbox_uid)
                .await?;
            // The cold name and owner chain establish provenance when creation
            // timestamps are equal at Kubernetes API precision.
            if pod.metadata.creation_timestamp.as_ref()? < member_created {
                return None;
            }
            if let Some(failure) = exhausted_startup_budget(&pod) {
                tracing::warn!(
                    sandbox_uid,
                    pod_uid,
                    starts = failure.consecutive,
                    failure_class = %failure.class,
                    "native runtime exhausted its startup budget before binding"
                );
                return Some(AdapterError::RuntimeStartupHold(failure));
            }
            let runtime_started = model::pod_started_binding(member, &pod).is_ok();
            let conditions = member.data.pointer("/status/conditions")?.as_array()?;
            for condition in conditions {
                if cma_sandbox_adapter::running_member_ready_pending(
                    member.metadata.generation,
                    condition["observedGeneration"].as_i64(),
                    condition["type"].as_str(),
                    condition["status"].as_str(),
                    runtime_started,
                ) {
                    return Some(AdapterError::NativeClaimNotReady(
                        NativeClaimGuardReason::RunningMemberPending,
                    ));
                }
            }
            None
        })
        .await;
        // The ordinary readiness retry still owns a missing or incomplete proof.
        result.ok().flatten()
    }

    // Used only while open: establish a replacement boot without waiting for Ready.
    // A ready binding also preserves the acknowledged-assignment fast path.
    pub(crate) async fn startup_boot(
        &self,
        object: &DynamicObject,
    ) -> Option<(String, Option<PodBinding>)> {
        let pod = self.pods.get_opt(&object.name_any()).await.ok()?;
        let pod = self.owned_pod_from_opt(object, pod).ok()?;
        let boot = pod.uid().filter(|uid| !uid.is_empty())?;
        let binding = (object.metadata.deletion_timestamp.is_none() && model::ready(object))
            .then(|| model::pod_binding(object, &pod).ok())
            .flatten();
        Some((boot, binding))
    }

    pub(crate) async fn startup_waiting_evidence(
        &self,
        runtime: &crate::RuntimeHandle,
    ) -> Option<(String, Option<StartupTermination>)> {
        let object = self.get(runtime).await.ok()??;
        let pod = self.pods.get_opt(&object.name_any()).await.ok()?;
        let pod = self.owned_pod_from_opt(&object, pod).ok()?;
        let boot = pod.uid().filter(|uid| !uid.is_empty())?;
        Some((boot, termination(&pod)))
    }
}

fn startup_history(pod: &Pod, expected: &PodBinding) -> Option<StartupHistory> {
    if pod.metadata.deletion_timestamp.is_some() {
        return None;
    }
    let status = pod.status.as_ref()?;
    if status.phase.as_deref() != Some("Running")
        || !status.conditions.as_ref().is_some_and(|conditions| {
            conditions
                .iter()
                .any(|condition| condition.type_ == "Ready" && condition.status == "True")
        })
    {
        return None;
    }
    let container = status
        .container_statuses
        .as_ref()?
        .iter()
        .find(|container| container.name == "runtime")?;
    let current = container.state.as_ref()?.running.as_ref()?;
    let current_process = container.container_id.as_deref()?;
    let previous = container.last_state.as_ref()?.terminated.as_ref()?;
    if !container.ready
        || Some(container.restart_count) != expected.runtime_restart_count
        || Some(current_process) != expected.runtime_container_id.as_deref()
        || previous
            .container_id
            .as_deref()
            .is_none_or(|id| id.is_empty() || id == current_process)
        || previous.exit_code == 0
    {
        return None;
    }
    let started: std::time::SystemTime = previous.started_at.as_ref()?.0.into();
    let finished: std::time::SystemTime = previous.finished_at.as_ref()?.0.into();
    let current_started: std::time::SystemTime = current.started_at.as_ref()?.0.into();
    if finished > current_started || current_started > std::time::SystemTime::now() {
        return None;
    }
    let duration = finished.duration_since(started).ok()?;
    Some(StartupHistory {
        class: termination(pod)?.class,
        duration,
    })
}

pub(super) fn termination(pod: &Pod) -> Option<StartupTermination> {
    let status = pod
        .status
        .as_ref()?
        .container_statuses
        .as_ref()?
        .iter()
        .find(|status| status.name == "runtime")?;
    termination_evidence(status.last_state.as_ref()?.terminated.as_ref()?)
}

fn exhausted_startup_budget(pod: &Pod) -> Option<RuntimeStartupFailure> {
    if pod.metadata.deletion_timestamp.is_some() {
        return None;
    }
    let runtime = pod
        .status
        .as_ref()?
        .container_statuses
        .as_ref()?
        .iter()
        .find(|status| status.name == "runtime")?;
    if runtime.ready {
        return None;
    }
    let state = runtime.state.as_ref()?;
    let waiting = state
        .waiting
        .as_ref()
        .and_then(|state| state.reason.as_deref());
    let terminated = match (state.terminated.as_ref(), waiting) {
        (Some(terminated), _) => terminated,
        (None, Some("CrashLoopBackOff")) => runtime.last_state.as_ref()?.terminated.as_ref()?,
        _ => return None,
    };
    // Kubelet counts restarts after the first start. During CrashLoopBackOff
    // lastState describes the terminated attempt while the next start backs off.
    let starts = u32::try_from(runtime.restart_count).ok()?.saturating_add(1);
    let evidence = termination_evidence(terminated)?;
    (starts >= RuntimeStartupFailure::START_LIMIT
        && evidence.failed
        && !evidence.process.is_empty())
    .then(|| RuntimeStartupFailure::new(evidence.class, starts))
}

fn termination_evidence(terminated: &ContainerStateTerminated) -> Option<StartupTermination> {
    let oom = terminated.reason.as_deref() == Some("OOMKilled");
    Some(StartupTermination {
        process: terminated.container_id.clone()?,
        failed: terminated.exit_code != 0 || oom,
        class: if oom {
            RuntimeStartupFailureClass::OutOfMemory
        } else if terminated.signal.is_some_and(|signal| signal != 0) {
            RuntimeStartupFailureClass::Terminated
        } else {
            RuntimeStartupFailureClass::ExitedBeforeServing
        },
        finished_at: terminated.finished_at.as_ref()?.0.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
