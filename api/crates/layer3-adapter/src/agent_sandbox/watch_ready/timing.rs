//! Record the last delivered watch evidence even when the owning future is dropped.
use super::{
    claim_guard, model, AgentSandboxClient, Duration, Instant, ReadinessWatches, RuntimeHandle,
};
use crate::agent_sandbox::{resume_timing::identity_digest, AgentSandboxConfig};
use k8s_openapi::{apimachinery::pkg::apis::meta::v1::Time, jiff::Timestamp};

pub(super) struct WaitTiming<'a> {
    pub(super) watches: ReadinessWatches<'a>,
    pub(super) outcome: &'static str,
    runtime: &'a RuntimeHandle,
    uid: &'a str,
    config: &'a AgentSandboxConfig,
    generation: Option<u64>,
    started: Instant,
    wall_ms: i64,
}

impl<'a> WaitTiming<'a> {
    pub(super) fn new(
        client: &'a AgentSandboxClient,
        runtime: &'a RuntimeHandle,
        name: &'a str,
        uid: &'a str,
        timeout: Duration,
        generation: Option<u64>,
    ) -> Self {
        Self {
            watches: ReadinessWatches::new(client, name, timeout),
            outcome: "caller_cancelled",
            runtime,
            uid,
            config: &client.config,
            generation,
            started: Instant::now(),
            wall_ms: Timestamp::now().as_millisecond(),
        }
    }
}

impl Drop for WaitTiming<'_> {
    fn drop(&mut self) {
        let elapsed = self.started.elapsed();
        if self.outcome == "ready" && elapsed < Duration::from_secs(5) {
            return;
        }
        let member = &self.watches.member;
        let pod = &self.watches.pod;
        let owned = pod
            .current
            .as_ref()
            .filter(|p| model::owned_pod(p, self.config, pod.name, self.uid));
        let member_state = match &member.current {
            Some(m) if m.metadata.uid.as_deref() != Some(self.uid) => "replaced",
            Some(m) if m.metadata.deletion_timestamp.is_some() => "deleting",
            Some(m) if model::ready(m) => "ready",
            Some(_) => "pending",
            None if member.synced => "absent",
            None => "unsynced",
        };
        let status = owned.and_then(|p| p.status.as_ref());
        let container = status
            .and_then(|s| s.container_statuses.as_ref())
            .and_then(|cs| cs.iter().find(|c| c.name == "runtime"))
            .and_then(|c| c.state.as_ref());
        let waiting = container.and_then(|c| c.waiting.as_ref());
        let claimed_member = member
            .current
            .as_ref()
            .filter(|m| m.metadata.uid.as_deref() == Some(self.uid));
        let pod_state = match owned {
            Some(p) if p.metadata.deletion_timestamp.is_some() => "deleting",
            Some(p)
                if claimed_member
                    .is_some_and(|m| claim_guard::unschedulable_condition(m, p).is_some()) =>
            {
                "unschedulable"
            }
            Some(p) if waiting.is_some() => claim_guard::terminal_waiting_reason(p).unwrap_or(
                match waiting.and_then(|w| w.reason.as_deref()) {
                    Some("ContainerCreating") => "ContainerCreating",
                    Some("PodInitializing") => "PodInitializing",
                    _ => "waiting",
                },
            ),
            Some(_) if container.is_some_and(|c| c.running.is_some()) => "running",
            Some(_) => "observed",
            None if pod.current.is_some() => "foreign",
            None if pod.synced => "absent",
            None => "unsynced",
        };
        let seen_ms = |at: Instant| at.duration_since(self.started).as_millis() as u64;
        // Provider clock offsets are signed. A retained or already running Pod can predate the wait.
        let provider_ms = |t: &Time| t.0.as_millisecond() - self.wall_ms;
        let transition = |kind| {
            status?
                .conditions
                .as_ref()?
                .iter()
                .find(|c| c.type_ == kind && c.status == "True")?
                .last_transition_time
                .as_ref()
        };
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
            outcome = self.outcome,
            runtime_digest = identity_digest(&self.runtime.0),
            generation = self.generation,
            elapsed_ms = elapsed.as_millis() as u64,
            member_state,
            observed_generation,
            member_seen_ms = member.current.as_ref().and(member.first_seen).map(seen_ms),
            member_update_ms = member.current.as_ref().and(member.last_change).map(seen_ms),
            pod_state,
            pod_uid_digest = owned
                .and_then(|p| p.metadata.uid.as_deref())
                .map(identity_digest),
            pod_seen_ms = owned.and(pod.first_seen).map(seen_ms),
            pod_update_ms = owned.and(pod.last_change).map(seen_ms),
            pod_created_ms = owned
                .and_then(|p| p.metadata.creation_timestamp.as_ref())
                .map(provider_ms),
            pod_scheduled_ms = transition("PodScheduled").map(provider_ms),
            runtime_started_ms = runtime_start.map(provider_ms),
            pod_ready_ms = transition("Ready").map(provider_ms),
            member_reconnects = member.attempts.saturating_sub(1),
            pod_reconnects = pod.attempts.saturating_sub(1),
            "Native provider readiness wait"
        );
    }
}
