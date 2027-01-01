//! Exact owned Pod evidence for the native runtime startup breaker.
use std::{
    future::Future,
    time::{Duration, SystemTime},
};

use cma_sandbox_contract::error::RuntimeStartupFailureClass;
use k8s_openapi::{
    api::core::v1::{ContainerStateTerminated, Pod},
    apimachinery::pkg::apis::meta::v1::Time,
};
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{
    claim_guard::runtime_container,
    model_pod_binding::PodBinding,
    startup_termination_policy::{
        startup_birth_order, startup_boot_can_bind, startup_cold_member, startup_exhaustion_count,
        startup_exhaustion_eligible, startup_failure_class, startup_has_ready_condition,
        startup_history_binding, startup_history_can_sample, startup_history_phase,
        startup_history_time, startup_owned_pod_identity, startup_prior_or_current,
        StartupFailureRoute,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupIncarnation {
    pub boot: String,
    pub process: String,
    pub restart: u32,
}

#[derive(Clone, Debug)]
pub struct StartupTermination {
    pub process: String,
    pub failed: bool,
    pub class: RuntimeStartupFailureClass,
    pub finished_at: SystemTime,
}

#[derive(Clone, Debug)]
pub struct StartupHistory {
    pub class: RuntimeStartupFailureClass,
    pub duration: Duration,
}

pub struct ColdStartup<'a> {
    pub claim_name: &'a str,
    pub member: &'a DynamicObject,
    pub budget: Duration,
    pub start_limit: u32,
}

pub struct PreBindStartupFailure {
    pub class: RuntimeStartupFailureClass,
    pub consecutive: u32,
}

// formal: no decision — Borrow the same opaque Pod UID from the admitted binding.
pub fn startup_boot_identity(binding: &PodBinding) -> &str {
    &binding.pod_uid
}

// formal: blocked — Keep the existing container ID and representable recorded restart count. | Contract Pod binding, checked runtime identity and integer conversion | Do not infer a process ID or a restart count. | native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
pub fn startup_incarnation(binding: &PodBinding) -> Option<StartupIncarnation> {
    let process = binding.runtime_container_id.as_deref();
    let count = binding.runtime_restart_count;
    if !super::runtime_recovery_policy::recovery_container_present(process, count) {
        return None;
    }
    Some(StartupIncarnation {
        boot: binding.pod_uid.clone(),
        process: process?.to_owned(),
        restart: count?.try_into().ok()?,
    })
}

// formal: blocked — Read the exact original named Pod before admitting startup evidence. | Kubernetes named GET and original Layer 3 ownership | Verify the observed name and UID before consulting the same ownership predicate. | startup_evidence_tests::startup_breaker_mismatched_evidence_identity_cannot_reject_delivery_or_change_count
pub async fn read_owned_startup_pod(
    pods: &Api<Pod>,
    name: &str,
    uid: &str,
    owned: impl FnOnce(&Pod) -> bool,
) -> Option<Pod> {
    let pod = pods.get(name).await.ok()?;
    if !startup_owned_pod_identity(&pod.name_any(), pod.metadata.uid.as_deref(), name, uid)
        || !owned(&pod)
    {
        return None;
    }
    Some(pod)
}

// formal: blocked — Establish the startup boot from the same owned Pod. | Kubernetes optional GET and original ownership and binding callbacks | Keep the exact boot even before Ready, and offer the ready binding only when the Sandbox is live. | startup_breaker_tests::startup_breaker_replacement_boot_allows_immediate_delivery
pub async fn startup_boot(
    pods: &Api<Pod>,
    object: &DynamicObject,
    owned: impl FnOnce(Option<Pod>) -> Option<Pod>,
    ready: impl FnOnce() -> bool,
    bind: impl FnOnce(&Pod) -> Option<PodBinding>,
) -> Option<(String, Option<PodBinding>)> {
    let (boot, pod) = read_boot(pods, &object.name_any(), owned).await?;
    let deleting = object.metadata.deletion_timestamp.is_some();
    let binding = startup_boot_can_bind(deleting, (!deleting).then(ready))
        .then(|| bind(&pod))
        .flatten();
    Some((boot, binding))
}

// formal: blocked — Observe the current boot and its prior runtime termination. | Kubernetes optional GET and original ownership callback | Preserve a valid boot even if the termination receipt is absent. | startup_breaker_extended_tests::wait_ready_crash_loop_feeds_termination_into_startup_breaker_and_opens_hold
pub async fn startup_waiting_evidence(
    pods: &Api<Pod>,
    name: &str,
    owned: impl FnOnce(Option<Pod>) -> Option<Pod>,
) -> Option<(String, Option<StartupTermination>)> {
    let (boot, pod) = read_boot(pods, name, owned).await?;
    Some((boot, termination(&pod)))
}

// formal: blocked — Take the original optional provider Pod before projecting the boot. | Kubernetes optional GET and original ownership callback | The exact Pod UID must be present and nonempty. | startup_breaker_tests::startup_breaker_replacement_boot_allows_immediate_delivery
async fn read_boot(
    pods: &Api<Pod>,
    name: &str,
    owned: impl FnOnce(Option<Pod>) -> Option<Pod>,
) -> Option<(String, Pod)> {
    let pod = owned(pods.get_opt(name).await.ok()?)?;
    let boot = pod.uid().filter(|uid| !uid.is_empty())?;
    Some((boot, pod))
}

// formal: blocked — Observe startup exhaustion only for the original cold Claim and Pod. | Kubernetes time and named Pod reads under the original Claim readiness timeout | Require the cold name and member ownership first, then Claim time, owned Pod, exact reread and Pod time in that order. | native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
pub async fn pre_bind_startup_failure(
    pods: &Api<Pod>,
    cold: ColdStartup<'_>,
    member_owned: impl FnOnce() -> bool,
    claim_created: impl Future<Output = Option<Time>>,
    owned_candidate: impl FnOnce(Option<Pod>) -> Option<Pod>,
    owned_reread: impl FnOnce(&Pod, &str, &str) -> bool,
) -> Option<PreBindStartupFailure> {
    let sandbox_name = cold.member.metadata.name.as_deref()?;
    if !startup_cold_member(sandbox_name, cold.claim_name) || !member_owned() {
        return None;
    }
    let member_created = cold.member.metadata.creation_timestamp.as_ref()?;
    tokio::time::timeout(cold.budget, async {
        let claim_created = claim_created.await?;
        if !startup_birth_order(
            claim_created.0.as_nanosecond(),
            member_created.0.as_nanosecond(),
        ) {
            return None;
        }
        let sandbox_uid = cold
            .member
            .metadata
            .uid
            .as_deref()
            .filter(|uid| !uid.is_empty())?;
        let candidate = owned_candidate(pods.get_opt(sandbox_name).await.ok()?)?;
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
        let pod = read_owned_startup_pod(pods, pod_name, pod_uid, |pod| {
            owned_reread(pod, sandbox_name, sandbox_uid)
        })
        .await?;
        let pod_created = pod.metadata.creation_timestamp.as_ref()?;
        if !startup_birth_order(
            member_created.0.as_nanosecond(),
            pod_created.0.as_nanosecond(),
        ) {
            return None;
        }
        let failure = exhausted_startup_budget(&pod, cold.start_limit)?;
        tracing::warn!(
            sandbox_uid, pod_uid, starts = failure.consecutive,
            failure_class = %failure.class,
            "native runtime exhausted its startup budget before binding"
        );
        Some(failure)
    })
    .await
    .ok()
    .flatten()
}

// formal: blocked — Qualify the previous exit only against the current running container. | Kube Pod state and original SystemTime samples | Check live Ready phase, current container and its prior exit, then require chronological, completed history. | native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
pub fn startup_history(pod: &Pod, expected: &PodBinding) -> Option<StartupHistory> {
    let status = pod.status.as_ref()?;
    let conditions: Vec<_> = status
        .conditions
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|condition| (condition.type_.as_str(), condition.status.as_str()))
        .collect();
    if !startup_history_phase(
        pod.metadata.deletion_timestamp.is_some(),
        status.phase.as_deref(),
        startup_has_ready_condition(&conditions),
    ) {
        return None;
    }
    let container = runtime_container(pod)?;
    let current = container.state.as_ref()?.running.as_ref()?;
    let current_process = container.container_id.as_deref()?;
    let previous = container.last_state.as_ref()?.terminated.as_ref()?;
    if !startup_history_binding(
        container.ready,
        container.restart_count,
        expected.runtime_restart_count,
        current_process,
        expected.runtime_container_id.as_deref(),
        previous.container_id.as_deref(),
        previous.exit_code,
    ) {
        return None;
    }
    let started = previous.started_at.as_ref()?.0;
    let finished = previous.finished_at.as_ref()?.0;
    let current_started = current.started_at.as_ref()?.0;
    let now = startup_history_can_sample(finished.as_nanosecond(), current_started.as_nanosecond())
        .then(|| system_time_nanos(SystemTime::now()));
    if !startup_history_time(
        started.as_nanosecond(),
        finished.as_nanosecond(),
        current_started.as_nanosecond(),
        now,
    ) {
        return None;
    }
    let finished: SystemTime = finished.into();
    let duration = finished.duration_since(started.into()).ok()?;
    Some(StartupHistory {
        class: termination(pod)?.class,
        duration,
    })
}

// formal: blocked — Convert the sampled wall clock to signed Unix nanoseconds. | SystemTime epoch and Duration conversion | Preserve the sign and the full nanosecond precision, including pre-epoch samples. | startup_termination::tests::wall_clock_observation_keeps_signed_nanoseconds
fn system_time_nanos(time: SystemTime) -> i128 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos() as i128,
        Err(error) => -(error.duration().as_nanos() as i128),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_observation_keeps_signed_nanoseconds() {
        let epoch = SystemTime::UNIX_EPOCH;
        let one = Duration::from_nanos(1);
        assert_eq!(system_time_nanos(epoch - one), -1);
        assert_eq!(system_time_nanos(epoch), 0);
        assert_eq!(system_time_nanos(epoch + one), 1);
        assert_eq!(
            system_time_nanos(epoch + Duration::new(1, 999_999_999)),
            1_999_999_999,
        );
    }
}

// formal: blocked — Read only the runtime's prior termination for ordinary startup history. | Kube container status | Keep prior history distinct from cold pre-bind evidence. | native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
pub fn termination(pod: &Pod) -> Option<StartupTermination> {
    termination_evidence(
        runtime_container(pod)?
            .last_state
            .as_ref()?
            .terminated
            .as_ref()?,
    )
}

// formal: blocked — Qualify the actual cold attempt and retain the fixed failure class. | Kube container state and finished time | Current termination wins. Last termination is usable only during CrashLoopBackOff. | native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
pub fn exhausted_startup_budget(pod: &Pod, start_limit: u32) -> Option<PreBindStartupFailure> {
    let deleting = pod.metadata.deletion_timestamp.is_some();
    if !startup_exhaustion_eligible(deleting, None) {
        return None;
    }
    let runtime = runtime_container(pod)?;
    if !startup_exhaustion_eligible(deleting, Some(runtime.ready)) {
        return None;
    }
    let state = runtime.state.as_ref()?;
    let waiting = state
        .waiting
        .as_ref()
        .and_then(|state| state.reason.as_deref());
    let terminated = startup_prior_or_current(
        state.terminated.as_ref(),
        runtime
            .last_state
            .as_ref()
            .and_then(|state| state.terminated.as_ref()),
        waiting,
    )?;
    let evidence = termination_evidence(terminated)?;
    let consecutive = startup_exhaustion_count(
        deleting,
        runtime.ready,
        runtime.restart_count,
        start_limit,
        evidence.failed,
        &evidence.process,
    )?;
    Some(PreBindStartupFailure {
        class: evidence.class,
        consecutive,
    })
}

// formal: blocked — Produce content-free termination evidence from the original provider fields. | Kube finished time and Contract failure enum | Keep the verbatim container ID and carry only the proved classification. | native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
fn termination_evidence(terminated: &ContainerStateTerminated) -> Option<StartupTermination> {
    let (failed, route) = startup_failure_class(
        terminated.reason.as_deref(),
        terminated.signal,
        terminated.exit_code,
    );
    Some(StartupTermination {
        process: terminated.container_id.clone()?,
        failed,
        class: match route {
            StartupFailureRoute::OutOfMemory => RuntimeStartupFailureClass::OutOfMemory,
            StartupFailureRoute::Terminated => RuntimeStartupFailureClass::Terminated,
            StartupFailureRoute::ExitedBeforeServing => {
                RuntimeStartupFailureClass::ExitedBeforeServing
            }
        },
        finished_at: terminated.finished_at.as_ref()?.0.into(),
    })
}
