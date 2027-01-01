//! Record the last delivered readiness evidence when the caller stops waiting.

use super::{
    resume_timing::identity_digest,
    watch_timing_policy::{
        watch_member_label, watch_pod_label, watch_same_pod, watch_scheduler_label, watch_wait_log,
        watch_waiting_label, WatchMember, WatchPod,
    },
};
use k8s_openapi::{
    api::core::v1::{Pod, PodCondition},
    apimachinery::pkg::apis::meta::v1::Time,
    jiff::Timestamp,
};
use kube::api::DynamicObject;
use tokio::time::Instant;

// A successful placement replaces the earlier PodScheduled=False condition.
// Remember only the last bounded classification for this exact boot.
pub struct SchedulingDelay {
    uid: String,
    at: Option<Time>,
    reason: &'static str,
    classes: String,
}

impl SchedulingDelay {
    // formal: blocked — Read the qualified provider scheduler condition and record its fixed labels. | Kubernetes Pod and original owner predicate | Classify the original condition reason and retain the same Pod UID and provider timestamp. | watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
    pub fn pending(
        pod: &Pod,
        condition: Option<&PodCondition>,
        owned: impl FnOnce(&Pod) -> bool,
    ) -> Option<Self> {
        let condition = condition?;
        if !owned(pod) {
            return None;
        }
        Some(Self {
            uid: pod
                .metadata
                .uid
                .as_ref()
                .filter(|uid| !uid.is_empty())?
                .clone(),
            at: condition.last_transition_time.clone(),
            reason: watch_scheduler_label(condition.reason.as_deref()),
            classes: crate::scheduling_classes(condition.message.as_deref().unwrap_or_default())
                .join(","),
        })
    }
}

/// The most recent Watch evidence for exactly one object.
pub struct ReadinessObservation<'a, K> {
    pub current: Option<&'a K>,
    pub synced: bool,
    pub attempts: u32,
    pub first_seen: Option<Instant>,
    pub last_change: Option<Instant>,
}

pub struct WaitTiming {
    started: Instant,
    wall_ms: i64,
}

impl WaitTiming {
    // formal: no decision — Record the original monotonic and provider comparison clocks.
    pub fn start() -> Self {
        Self {
            started: Instant::now(),
            wall_ms: Timestamp::now().as_millisecond(),
        }
    }

    // formal: blocked — Publish only bounded readiness evidence from the existing Watch observations. | Kubernetes metadata/status, Tokio time and tracing | Qualify the actual Pod, preserve member and Pod state ordering, and publish only the original fixed labels and digests. | watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
    pub fn record(
        &self,
        runtime: &str,
        uid: &str,
        generation: Option<u64>,
        outcome: &str,
        delay: Option<&SchedulingDelay>,
        member: ReadinessObservation<'_, DynamicObject>,
        pod: ReadinessObservation<'_, Pod>,
        owned_pod: impl FnOnce(&Pod) -> bool,
        member_ready: impl FnOnce(&DynamicObject) -> bool,
        unschedulable: impl FnOnce(&DynamicObject, &Pod) -> bool,
        terminal_waiting_reason: impl FnOnce(&Pod) -> Option<&'static str>,
    ) {
        let elapsed = self.started.elapsed();
        if !watch_wait_log(outcome, elapsed.as_nanos()) {
            return;
        }
        let owned = pod.current.filter(|pod| owned_pod(pod));
        let member_state = watch_member_label(
            match member.current {
                Some(member) => WatchMember::Observed {
                    same_uid: watch_same_pod(member.metadata.uid.as_deref(), uid),
                    deleting: member.metadata.deletion_timestamp.is_some(),
                    ready: member_ready(member),
                },
                None => WatchMember::Missing,
            },
            member.synced,
        );
        let status = owned.and_then(|pod| pod.status.as_ref());
        let delay = delay.filter(|delay| {
            watch_same_pod(
                owned.and_then(|pod| pod.metadata.uid.as_deref()),
                &delay.uid,
            )
        });
        let container = status
            .and_then(|s| s.container_statuses.as_ref())
            .and_then(|cs| cs.iter().find(|c| c.name == "runtime"))
            .and_then(|c| c.state.as_ref());
        let waiting = container.and_then(|c| c.waiting.as_ref());
        let claimed_member = member
            .current
            .filter(|member| watch_same_pod(member.metadata.uid.as_deref(), uid));
        let pod_state = watch_pod_label(
            match owned {
                Some(pod) => WatchPod::Owned {
                    deleting: pod.metadata.deletion_timestamp.is_some(),
                    unschedulable: claimed_member.is_some_and(|member| unschedulable(member, pod)),
                    waiting: waiting.map(|waiting| {
                        terminal_waiting_reason(pod)
                            .unwrap_or_else(|| watch_waiting_label(waiting.reason.as_deref()))
                    }),
                    running: container.is_some_and(|state| state.running.is_some()),
                },
                None if pod.current.is_some() => WatchPod::Foreign,
                None => WatchPod::Missing,
            },
            pod.synced,
        );
        let seen_ms = |at: Instant| at.duration_since(self.started).as_millis() as u64;
        // Provider clock offsets are signed. A retained or already running Pod can predate the wait.
        let provider_ms = |t: &Time| t.0.as_millisecond() - self.wall_ms;
        let condition = |kind| {
            status?
                .conditions
                .as_ref()?
                .iter()
                .find(|c| c.type_ == kind)
        };
        let transition = |kind| {
            condition(kind)
                .filter(|c| c.status == "True")?
                .last_transition_time
                .as_ref()
        };
        let startable = condition("PodReadyToStartContainers");
        let runtime_start = container.and_then(|c| c.running.as_ref()?.started_at.as_ref());
        let observed_generation = claimed_member.and_then(|m| {
            m.metadata
                .annotations
                .as_ref()?
                .get("cma/runtime-generation")?
                .parse::<u64>()
                .ok()
        });
        tracing::info!(
            phase = "wait_ready",
            outcome,
            runtime_digest = identity_digest(runtime),
            generation,
            elapsed_ms = elapsed.as_millis() as u64,
            member_state,
            observed_generation,
            member_seen_ms = member.current.and(member.first_seen).map(seen_ms),
            member_update_ms = member.current.and(member.last_change).map(seen_ms),
            pod_state,
            pod_uid_digest = owned
                .and_then(|p| p.metadata.uid.as_deref())
                .map(identity_digest),
            pod_seen_ms = owned.and(pod.first_seen).map(seen_ms),
            pod_update_ms = owned.and(pod.last_change).map(seen_ms),
            pod_created_ms = owned
                .and_then(|p| p.metadata.creation_timestamp.as_ref())
                .map(provider_ms),
            pod_unscheduled_ms = delay.and_then(|d| d.at.as_ref()).map(provider_ms),
            pod_scheduling_reason = delay.map(|d| d.reason),
            pod_scheduling_classes = delay.map(|d| d.classes.as_str()).filter(|s| !s.is_empty()),
            pod_scheduled_ms = transition("PodScheduled").map(provider_ms),
            pod_ready_to_start_containers = startable.and_then(|c| match c.status.as_str() {
                "True" => Some(true),
                "False" => Some(false),
                _ => None,
            }),
            pod_ready_to_start_containers_ms =
                transition("PodReadyToStartContainers").map(provider_ms),
            runtime_started_ms = runtime_start.map(provider_ms),
            pod_ready_ms = transition("Ready").map(provider_ms),
            member_reconnects = member.attempts.saturating_sub(1),
            pod_reconnects = pod.attempts.saturating_sub(1),
            "Native provider readiness wait"
        );
    }
}
