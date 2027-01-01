//! Bounded create readiness observations never grant replacement authority.
use super::{
    claim_readiness_policy::{
        claim_binding_observation, claim_first_runtime_container, claim_first_schedule_condition,
        claim_readiness_inactive, claim_readiness_pending_schedule, claim_readiness_ready,
        claim_readiness_recheck_limit, claim_readiness_restart, claim_readiness_unschedulable,
        claim_recheck_decision, claim_recheck_on_time, claim_waiting_failure,
        ClaimObservationError, ClaimRecheckDecision, ClaimRecheckObservation, ClaimWaiting,
    },
    model_pod_binding::PodBinding,
    readiness_observation::NativeReadinessObservation,
};
pub use cma_sandbox_contract::error::NativeClaimGuardReason;
use k8s_openapi::api::core::v1::{ContainerStatus, Pod, PodCondition};
use kube::{api::DynamicObject, ResourceExt};
use std::{future::Future, time::Duration};
use tokio::time::Instant;

pub use crate::scheduling_classes;

pub const BUDGET: Duration = Duration::from_secs(2);
pub const POLL: Duration = Duration::from_millis(100);
pub const HOME_RECHECK_BUDGET: Duration = Duration::from_secs(1);

tokio::task_local! {
    static INITIAL_HOME_AUTHORITY_DEADLINE: Option<Instant>;
}

/// Scope the extra read to a caller holding initial Sandbox work authority.
// formal: blocked — Scope only the original initial Home deadline over the caller’s future. | Tokio task-local context | Run the original future within the exact supplied deadline. | claim_readiness::native_claim_readiness_preserves_restart_and_deadline
pub async fn with_initial_native_home_readiness_recheck<T>(
    deadline: Option<Instant>,
    work: impl Future<Output = T>,
) -> T {
    INITIAL_HOME_AUTHORITY_DEADLINE.scope(deadline, work).await
}

pub trait ClaimReadinessError {
    fn refused(reason: NativeClaimGuardReason) -> Self;
    fn reason(&self) -> Option<NativeClaimGuardReason>;
    fn rejected(message: &'static str) -> Self;
    fn unavailable(&self) -> bool;
    fn at_capacity(&self) -> bool;
}

pub struct Sample {
    pub binding: Option<(DynamicObject, Pod, PodBinding)>,
    pod_uid: String,
    restart_count: Option<i32>,
    pub waiting_failure: Option<NativeClaimGuardReason>,
    inactive: bool,
}

// formal: blocked — Read the first runtime container’s exact waiting reason from Kubernetes. | Kubernetes Pod metadata and container fields | A terminating Pod produces no reason and only the five historical reason tags qualify. | claim_readiness::native_claim_readiness_preserves_scheduler_evidence
pub fn terminal_waiting_reason(pod: &Pod) -> Option<&'static str> {
    let reason = observed_waiting_reason(runtime_container(pod)?)?;
    super::claim_readiness_policy::claim_live_terminal_reason(
        pod.metadata.deletion_timestamp.is_some(),
        reason,
    )
}

// formal: core — Select the first runtime container from all original Kubernetes status names. | agent_sandbox::claim_readiness_policy::claim_first_runtime_container
pub(super) fn runtime_container(pod: &Pod) -> Option<&ContainerStatus> {
    let containers = pod.status.as_ref()?.container_statuses.as_ref()?;
    let names: Vec<_> = containers
        .iter()
        .map(|container| container.name.as_str())
        .collect();
    let index = claim_first_runtime_container(&names)?;
    containers.get(index)
}

// formal: blocked — Project the selected runtime container's waiting reason. | Kubernetes container status | Read the original optional waiting fields in order. | claim_readiness::claim_readiness_selects_first_matching_provider_row
fn observed_waiting_reason(container: &ContainerStatus) -> Option<&str> {
    container
        .state
        .as_ref()?
        .waiting
        .as_ref()?
        .reason
        .as_deref()
}

/// Call only after validating this Pod's exact Sandbox owner and namespace.
// formal: blocked — Build the same Claim readiness sample from the selected runtime and observed member and Pod. | Kubernetes status, original readiness and binding validators | Refuse unschedulable before considering readiness, retain the actual UID and restart count, and preserve the original pending and binding outcomes. | claim_readiness::native_claim_readiness_preserves_scheduler_evidence
pub fn sample<E: ClaimReadinessError>(
    member: &DynamicObject,
    pod: &Pod,
    member_ready: impl FnOnce(&DynamicObject) -> bool,
    pod_binding: impl FnOnce(&DynamicObject, &Pod) -> Result<PodBinding, E>,
) -> Result<Sample, E> {
    let pod_uid = pod
        .uid()
        .filter(|uid| !uid.is_empty())
        .ok_or_else(|| E::rejected("guarded Pod has no UID"))?;
    if let Some(condition) = unschedulable_condition(member, pod) {
        if let Some(message) = condition.message.as_deref() {
            for class in scheduling_classes(message) {
                tracing::warn!(parent: None, scheduler_class = class, "Native Claim placement deferred");
            }
        }
        return Err(E::refused(NativeClaimGuardReason::Unschedulable));
    }
    let container = runtime_container(pod);
    let inactive = claim_readiness_inactive(
        member.metadata.deletion_timestamp.is_some(),
        pod.metadata.deletion_timestamp.is_some(),
        pod.status
            .as_ref()
            .and_then(|status| status.phase.as_deref()),
        container
            .and_then(|value| value.state.as_ref())
            .is_some_and(|state| state.terminated.is_some()),
    );
    let waiting_failure = match claim_waiting_failure(
        member.metadata.deletion_timestamp.is_some(),
        pod.metadata.deletion_timestamp.is_some(),
        container.and_then(observed_waiting_reason),
    ) {
        ClaimWaiting::None => None,
        ClaimWaiting::CrashLoop => Some(NativeClaimGuardReason::CrashLoop),
        ClaimWaiting::ContainerBlocked => Some(NativeClaimGuardReason::ContainerBlocked),
    };
    let ready = claim_readiness_ready(
        member_ready(member),
        member.metadata.deletion_timestamp.is_some(),
        container.is_some_and(|value| value.ready),
        container
            .and_then(|value| value.state.as_ref())
            .is_some_and(|state| state.running.is_some()),
    );
    let binding = if ready {
        claim_binding_observation(pod_binding(member, pod).map_err(classify_read_error))?
            .map(|binding| (member.clone(), pod.clone(), binding))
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

// formal: blocked — Read the selected PodScheduled condition only for the nonterminating member. | Kubernetes condition and metadata | Use the exact Unschedulable condition on the live Pending Pod. | claim_readiness::native_claim_readiness_preserves_scheduler_evidence
pub fn unschedulable_condition<'a>(
    member: &DynamicObject,
    pod: &'a Pod,
) -> Option<&'a PodCondition> {
    if member.metadata.deletion_timestamp.is_some() {
        return None;
    }
    pending_schedule(pod).filter(|condition| {
        claim_readiness_unschedulable(
            member.metadata.deletion_timestamp.is_some(),
            condition.reason.as_deref(),
        )
    })
}

// formal: core — Apply the liveness, node and phase gate before selecting the first matching original scheduler condition. | agent_sandbox::claim_readiness_policy::claim_first_schedule_condition
pub fn pending_schedule(pod: &Pod) -> Option<&PodCondition> {
    let status = pod.status.as_ref()?;
    if !claim_readiness_pending_schedule(
        pod.metadata.deletion_timestamp.is_some(),
        pod.spec.is_some(),
        pod.spec.as_ref().and_then(|spec| spec.node_name.as_deref()),
        status.phase.as_deref(),
    ) {
        return None;
    }
    let conditions = status.conditions.as_ref()?;
    let observations: Vec<_> = conditions
        .iter()
        .map(|condition| (condition.type_.as_str(), condition.status.as_str()))
        .collect();
    let index = claim_first_schedule_condition(&observations)?;
    conditions.get(index)
}

// formal: core — Use the original task-local authority limit for the bounded Home read. | agent_sandbox::claim_readiness_policy::claim_readiness_recheck_limit
pub async fn wait_home<F, Fut, E: ClaimReadinessError>(observe: F) -> Result<PodBinding, E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Sample, E>>,
{
    let deadline = INITIAL_HOME_AUTHORITY_DEADLINE
        .try_with(|deadline| *deadline)
        .ok()
        .flatten();
    wait_with_recheck("home", deadline, observe)
        .await
        .map(|(_, _, binding)| binding)
}

// formal: blocked — Route original provider error categories while retaining the full error. | Layer 3 ClaimReadinessError | Keep a capacity refusal separate from the unavailable retry. | claim_readiness::native_claim_readiness_preserves_restart_and_deadline
fn classify_read_error<E: ClaimReadinessError>(error: E) -> ClaimObservationError<E> {
    if error.unavailable() {
        ClaimObservationError::Unavailable(error)
    } else if error.at_capacity() {
        ClaimObservationError::Capacity(error)
    } else {
        ClaimObservationError::Other(error)
    }
}

// formal: blocked — Preserve the original two-second read, one authority-bounded recheck, and timeout classification. | Tokio time, readiness observation and original error ports | Only timed-out reads with remaining authority recheck. Keep the same witness, exact deadline and typed outcome. | claim_readiness::native_claim_readiness_preserves_restart_and_deadline
pub async fn wait_with_recheck<F, Fut, E: ClaimReadinessError>(
    stage: &'static str,
    recheck_authority_deadline: Option<Instant>,
    mut observe: F,
) -> Result<(DynamicObject, Pod, PodBinding), E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Sample, E>>,
{
    let readiness = NativeReadinessObservation::default();
    let mut previous = None;
    let initial = bounded(stage, &readiness, async {
        loop {
            let observed = readiness
                .observe(async { validated_binding::<E>(observe().await?, &mut previous) })
                .await;
            if let Some(binding) =
                claim_binding_observation(observed.map_err(classify_read_error))?.flatten()
            {
                return Ok(binding);
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    let Some(authority) = recheck_authority_deadline else {
        return initial;
    };
    let start = Instant::now();
    if !claim_readiness_recheck_limit(
        initial.as_ref().err().and_then(ClaimReadinessError::reason)
            == Some(NativeClaimGuardReason::TimedOut),
        authority
            .checked_duration_since(start)
            .map(|remaining| remaining.as_nanos()),
    ) {
        return initial;
    }
    // Only a completed, freshly validated read can recover an ambiguous timeout.
    let deadline = (start + HOME_RECHECK_BUDGET).min(authority);
    let result = tokio::time::timeout_at(deadline, observe()).await.ok();
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .map(|time| time.as_nanos())
    };
    let inactive = result.as_ref().is_some_and(|observation| {
        observation.as_ref().is_ok_and(|sample| {
            super::claim_readiness_policy::claim_recheck_inactive(sample.inactive, remaining())
        })
    });
    let observed = if inactive {
        Some(ClaimRecheckObservation::Inactive)
    } else {
        result
            .and_then(|observation| claim_recheck_on_time(Some(observation), remaining()))
            .map(|observation| {
                ClaimRecheckObservation::Binding(
                    observation
                        .and_then(|sample| validated_binding::<E>(sample, &mut previous))
                        .map_err(classify_read_error),
                )
            })
    };
    let (outcome, binding) = match claim_recheck_decision(initial, observed) {
        ClaimRecheckDecision::Timeout(initial) => ("timeout", initial),
        ClaimRecheckDecision::Inactive => (
            "inactive",
            Err(E::refused(NativeClaimGuardReason::Inactive)),
        ),
        ClaimRecheckDecision::Ready(binding) => ("ready", Ok(binding)),
        ClaimRecheckDecision::Pending => {
            ("pending", Err(E::refused(NativeClaimGuardReason::Pending)))
        }
        ClaimRecheckDecision::Unavailable(initial) => ("unavailable", initial),
        ClaimRecheckDecision::Refused(error) => ("refused", Err(error)),
    };
    metrics::counter!("cma_native_home_readiness_recheck_total", "outcome" => outcome).increment(1);
    tracing::debug!(
        outcome,
        elapsed_ms = start.elapsed().as_millis() as u64,
        "Native home readiness rechecked"
    );
    binding
}

// formal: core — Refuse the original waiting state, then pass the actual previous and observed restart counts to the rule. | agent_sandbox::claim_readiness_policy::claim_readiness_restart
pub fn validated_binding<E: ClaimReadinessError>(
    observed: Sample,
    previous: &mut Option<(String, i32)>,
) -> Result<Option<(DynamicObject, Pod, PodBinding)>, E> {
    if let Some(reason) = observed.waiting_failure {
        return Err(E::refused(reason));
    }
    if let Some(count) = observed.restart_count {
        if claim_readiness_restart(
            previous.as_ref().map(|(uid, prior)| (uid.as_str(), *prior)),
            &observed.pod_uid,
            count,
        ) {
            return Err(E::refused(NativeClaimGuardReason::Restarting));
        }
        *previous = Some((observed.pod_uid, count));
    }
    Ok(observed.binding)
}

/// Read-only waits can be cancelled without losing an effect acknowledgement.
// formal: blocked — Bound the read-only observation and label the returned original result. | Tokio time, metrics and tracing | Preserve the original budget and distinguish validated Pending and each typed reason. | claim_readiness::native_claim_readiness_preserves_restart_and_deadline
pub async fn bounded<T, E: ClaimReadinessError>(
    stage: &'static str,
    readiness: &NativeReadinessObservation,
    observe: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let mut metric = ObservationMetric::new(stage);
    let result = tokio::time::timeout(BUDGET, observe)
        .await
        .unwrap_or_else(|_| {
            Err(E::refused(readiness.timeout(
                NativeClaimGuardReason::Pending,
                NativeClaimGuardReason::TimedOut,
            )))
        });
    let reason = result.as_ref().err().and_then(ClaimReadinessError::reason);
    metric.outcome = bounded_outcome(reason, result.is_ok());
    if let Some(reason) = reason {
        tracing::warn!(stage, reason = %reason, "Native create readiness deferred; retaining assigned identity");
    }
    result
}

// formal: blocked — Label each foreign readiness reason and result exactly once. | Sandbox Contract NativeClaimGuardReason | Keep both untyped result outcomes and every existing metric label. | bounded_outcome_preserves_all_reason_labels
fn bounded_outcome(reason: Option<NativeClaimGuardReason>, succeeded: bool) -> &'static str {
    match reason {
        Some(NativeClaimGuardReason::Pending) => "pending",
        Some(NativeClaimGuardReason::TimedOut) => "timeout",
        Some(NativeClaimGuardReason::Unschedulable) => "unschedulable",
        Some(NativeClaimGuardReason::CrashLoop) => "crash_loop",
        Some(NativeClaimGuardReason::ContainerBlocked) => "container_blocked",
        Some(NativeClaimGuardReason::Restarting) => "restarting",
        Some(NativeClaimGuardReason::Inactive) => "inactive",
        None if succeeded => "ready",
        None => "error",
    }
}

#[cfg(test)]
#[test]
fn bounded_outcome_preserves_all_reason_labels() {
    for (reason, expected) in [
        (NativeClaimGuardReason::Pending, "pending"),
        (NativeClaimGuardReason::TimedOut, "timeout"),
        (NativeClaimGuardReason::Unschedulable, "unschedulable"),
        (NativeClaimGuardReason::CrashLoop, "crash_loop"),
        (
            NativeClaimGuardReason::ContainerBlocked,
            "container_blocked",
        ),
        (NativeClaimGuardReason::Restarting, "restarting"),
        (NativeClaimGuardReason::Inactive, "inactive"),
    ] {
        assert_eq!(bounded_outcome(Some(reason), false), expected);
        assert_eq!(bounded_outcome(Some(reason), true), expected);
    }
    assert_eq!(bounded_outcome(None, true), "ready");
    assert_eq!(bounded_outcome(None, false), "error");
}

struct ObservationMetric {
    started: std::time::Instant,
    stage: &'static str,
    outcome: &'static str,
}

impl ObservationMetric {
    // formal: no decision — Record the current clock, original stage and initial cancellation label.
    fn new(stage: &'static str) -> Self {
        Self {
            started: std::time::Instant::now(),
            stage,
            outcome: "cancelled",
        }
    }
}

impl Drop for ObservationMetric {
    // formal: blocked — Publish one timing and outcome observation at the end of the read. | Metrics and monotonic elapsed time | Use the original stage and the disposition recorded by the bounded read. | claim_readiness::native_claim_readiness_preserves_restart_and_deadline
    fn drop(&mut self) {
        metrics::counter!("cma_native_claim_guard_total", "stage" => self.stage, "outcome" => self.outcome).increment(1);
        metrics::histogram!("cma_native_claim_guard_seconds", "stage" => self.stage, "outcome" => self.outcome).record(self.started.elapsed().as_secs_f64());
    }
}
