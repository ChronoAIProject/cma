//! Bounded create readiness observations never grant replacement authority.
use super::{model, AgentSandboxClient, PodBinding};
use crate::{AdapterError, Result, RuntimeHandle};
use k8s_openapi::api::core::v1::{Pod, PodCondition};
use kube::{api::DynamicObject, ResourceExt};
use std::{future::Future, time::Duration};
use tokio::time::Instant;

mod scheduling;
pub(super) use scheduling::classes as scheduling_classes;

pub(super) const BUDGET: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(100);
const HOME_RECHECK_BUDGET: Duration = Duration::from_secs(1);

tokio::task_local! {
    static INITIAL_HOME_AUTHORITY_DEADLINE: Option<Instant>;
}

/// Scope the extra read to a caller holding initial Sandbox work authority.
pub async fn with_initial_native_home_readiness_recheck<T>(
    deadline: Option<Instant>,
    work: impl Future<Output = T>,
) -> T {
    INITIAL_HOME_AUTHORITY_DEADLINE.scope(deadline, work).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NativeClaimGuardReason {
    #[error("readiness deadline reached after a validated pending observation")]
    Pending,
    #[error("readiness deadline reached")]
    TimedOut,
    #[error("runtime pod is unschedulable")]
    Unschedulable,
    #[error("runtime container is in CrashLoopBackOff")]
    CrashLoop,
    #[error("runtime container cannot start")]
    ContainerBlocked,
    #[error("runtime container restarted during readiness observation")]
    Restarting,
    #[error("runtime Pod or Sandbox is terminal or being removed")]
    Inactive,
}

pub(super) struct Sample {
    binding: Option<(DynamicObject, Pod, PodBinding)>,
    pod_uid: String,
    restart_count: Option<i32>,
    waiting_failure: Option<NativeClaimGuardReason>,
    inactive: bool,
}

pub(super) fn terminal_waiting_reason(pod: &Pod) -> Option<&'static str> {
    if pod.metadata.deletion_timestamp.is_some() {
        return None;
    }
    let reason = pod
        .status
        .as_ref()?
        .container_statuses
        .as_ref()?
        .iter()
        .find(|value| value.name == "runtime")?
        .state
        .as_ref()?
        .waiting
        .as_ref()?
        .reason
        .as_deref()?;
    match reason {
        "CrashLoopBackOff" => Some("CrashLoopBackOff"),
        "ImagePullBackOff" => Some("ImagePullBackOff"),
        "ErrImagePull" => Some("ErrImagePull"),
        "CreateContainerConfigError" => Some("CreateContainerConfigError"),
        "InvalidImageName" => Some("InvalidImageName"),
        _ => None,
    }
}

/// Call only after validating this Pod's exact Sandbox owner and namespace.
pub(super) fn sample(member: &DynamicObject, pod: &Pod) -> Result<Sample> {
    let pod_uid = pod
        .uid()
        .filter(|uid| !uid.is_empty())
        .ok_or_else(|| super::rejected("guarded Pod has no UID"))?;
    if let Some(condition) = unschedulable_condition(member, pod) {
        if let Some(message) = condition.message.as_deref() {
            for class in scheduling_classes(message) {
                tracing::warn!(parent: None, scheduler_class = class, "Native Claim placement deferred");
            }
        }
        return Err(AdapterError::NativeClaimNotReady(
            NativeClaimGuardReason::Unschedulable,
        ));
    }
    let container = pod
        .status
        .as_ref()
        .and_then(|status| status.container_statuses.as_ref())
        .and_then(|containers| containers.iter().find(|value| value.name == "runtime"));
    let inactive = member.metadata.deletion_timestamp.is_some()
        || pod.metadata.deletion_timestamp.is_some()
        || pod
            .status
            .as_ref()
            .is_some_and(|status| matches!(status.phase.as_deref(), Some("Failed" | "Succeeded")))
        || container
            .and_then(|value| value.state.as_ref())
            .is_some_and(|state| state.terminated.is_some());
    let waiting_failure = if member.metadata.deletion_timestamp.is_some() {
        None
    } else {
        match terminal_waiting_reason(pod) {
            Some("CrashLoopBackOff") => Some(NativeClaimGuardReason::CrashLoop),
            Some(_) => Some(NativeClaimGuardReason::ContainerBlocked),
            None => None,
        }
    };
    let ready = model::ready(member)
        && member.metadata.deletion_timestamp.is_none()
        && container.is_some_and(|value| {
            value.ready
                && value
                    .state
                    .as_ref()
                    .is_some_and(|state| state.running.is_some())
        });
    let binding = if ready {
        match model::pod_binding(member, pod) {
            Ok(binding) => Some((member.clone(), pod.clone(), binding)),
            Err(AdapterError::Unavailable(_)) => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    Ok(Sample {
        binding,
        pod_uid,
        restart_count: container.map(|value| value.restart_count),
        waiting_failure,
        inactive,
    })
}

pub(super) fn unschedulable_condition<'a>(
    member: &DynamicObject,
    pod: &'a Pod,
) -> Option<&'a PodCondition> {
    if member.metadata.deletion_timestamp.is_some() {
        return None;
    }
    pending_schedule(pod).filter(|condition| condition.reason.as_deref() == Some("Unschedulable"))
}

pub(super) fn pending_schedule(pod: &Pod) -> Option<&PodCondition> {
    // A bound or terminating Pod can retain an earlier scheduler condition.
    // Use the condition only while this exact Pod is still awaiting placement.
    if pod.metadata.deletion_timestamp.is_some()
        || !pod
            .spec
            .as_ref()
            .is_some_and(|spec| spec.node_name.as_deref().is_none_or(str::is_empty))
    {
        return None;
    }
    let status = pod.status.as_ref()?;
    if status.phase.as_deref() != Some("Pending") {
        return None;
    }
    status
        .conditions
        .as_ref()?
        .iter()
        .find(|condition| condition.type_ == "PodScheduled" && condition.status == "False")
}

pub(super) async fn wait_home<F, Fut>(observe: F) -> Result<PodBinding>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Sample>>,
{
    let deadline = INITIAL_HOME_AUTHORITY_DEADLINE
        .try_with(|deadline| *deadline)
        .ok()
        .flatten();
    wait_with_recheck("home", deadline, observe)
        .await
        .map(|(_, _, binding)| binding)
}

async fn wait_with_recheck<F, Fut>(
    stage: &'static str,
    recheck_authority_deadline: Option<Instant>,
    mut observe: F,
) -> Result<(DynamicObject, Pod, PodBinding)>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Sample>>,
{
    let readiness = super::NativeReadinessObservation::default();
    let mut previous = None;
    let initial = bounded(stage, &readiness, async {
        loop {
            match readiness
                .observe(async { validated_binding(observe().await?, &mut previous) })
                .await
            {
                Ok(Some(binding)) => return Ok(binding),
                Ok(None) | Err(AdapterError::Unavailable(_)) => {}
                Err(error) => return Err(error),
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    let (Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::TimedOut)), Some(authority)) =
        (&initial, recheck_authority_deadline)
    else {
        return initial;
    };
    let start = Instant::now();
    if start >= authority {
        return initial;
    }
    // Only a completed, freshly validated read can recover an ambiguous timeout.
    let deadline = (start + HOME_RECHECK_BUDGET).min(authority);
    let result = tokio::time::timeout_at(deadline, observe()).await;
    let (outcome, binding) = match result {
        Ok(Ok(sample)) if Instant::now() < deadline && sample.inactive => (
            "inactive",
            Err(AdapterError::NativeClaimNotReady(
                NativeClaimGuardReason::Inactive,
            )),
        ),
        Ok(observation) if Instant::now() < deadline => {
            match observation.and_then(|sample| validated_binding(sample, &mut previous)) {
                Ok(Some(binding)) => ("ready", Ok(binding)),
                Ok(None) => (
                    "pending",
                    Err(AdapterError::NativeClaimNotReady(
                        NativeClaimGuardReason::Pending,
                    )),
                ),
                Err(AdapterError::Unavailable(_) | AdapterError::AtCapacity(_)) => {
                    ("unavailable", initial)
                }
                Err(error) => ("refused", Err(error)),
            }
        }
        _ => ("timeout", initial),
    };
    metrics::counter!("cma_native_home_readiness_recheck_total", "outcome" => outcome).increment(1);
    tracing::debug!(
        outcome,
        elapsed_ms = start.elapsed().as_millis() as u64,
        "Native home readiness rechecked"
    );
    binding
}

pub(super) fn validated_binding(
    observed: Sample,
    previous: &mut Option<(String, i32)>,
) -> Result<Option<(DynamicObject, Pod, PodBinding)>> {
    if let Some(reason) = observed.waiting_failure {
        return Err(AdapterError::NativeClaimNotReady(reason));
    }
    if let Some(count) = observed.restart_count {
        if previous
            .as_ref()
            .is_some_and(|(uid, prior)| uid == &observed.pod_uid && count > *prior)
        {
            return Err(AdapterError::NativeClaimNotReady(
                NativeClaimGuardReason::Restarting,
            ));
        }
        *previous = Some((observed.pod_uid, count));
    }
    Ok(observed.binding)
}

/// Read-only waits can be cancelled without losing an effect acknowledgement.
pub(super) async fn bounded<T>(
    stage: &'static str,
    readiness: &super::NativeReadinessObservation,
    observe: impl Future<Output = Result<T>>,
) -> Result<T> {
    let mut metric = ObservationMetric::new(stage);
    let result = tokio::time::timeout(BUDGET, observe)
        .await
        .unwrap_or_else(|_| Err(readiness.timeout()));
    metric.outcome = match &result {
        Ok(_) => "ready",
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending)) => "pending",
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::TimedOut)) => "timeout",
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Unschedulable)) => {
            "unschedulable"
        }
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::CrashLoop)) => "crash_loop",
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::ContainerBlocked)) => {
            "container_blocked"
        }
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Restarting)) => "restarting",
        Err(AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Inactive)) => "inactive",
        Err(_) => "error",
    };
    if let Err(AdapterError::NativeClaimNotReady(reason)) = &result {
        tracing::warn!(stage, reason = %reason, "Native create readiness deferred; retaining assigned identity");
    }
    result
}

struct ObservationMetric {
    started: std::time::Instant,
    stage: &'static str,
    outcome: &'static str,
}

impl ObservationMetric {
    fn new(stage: &'static str) -> Self {
        Self {
            started: std::time::Instant::now(),
            stage,
            outcome: "cancelled",
        }
    }
}

impl Drop for ObservationMetric {
    fn drop(&mut self) {
        metrics::counter!("cma_native_claim_guard_total", "stage" => self.stage, "outcome" => self.outcome).increment(1);
        metrics::histogram!("cma_native_claim_guard_seconds", "stage" => self.stage, "outcome" => self.outcome).record(self.started.elapsed().as_secs_f64());
    }
}

impl AgentSandboxClient {
    pub(crate) fn native_claim_guard_enabled(&self) -> bool {
        self.config.native_claim_guard_enabled
    }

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
        wait_with_recheck("bind", None, || async {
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
mod tests;
