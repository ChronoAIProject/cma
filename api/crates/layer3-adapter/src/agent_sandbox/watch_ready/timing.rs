//! Layer 3 readiness Watch state and its diagnostic projection on drop.

use super::{claim_guard, model, AgentSandboxClient, Duration, ReadinessWatches, RuntimeHandle};
use crate::agent_sandbox::AgentSandboxConfig;
use cma_sandbox_adapter::watch_timing;
use k8s_openapi::api::core::v1::Pod;

pub(super) struct SchedulingDelay(watch_timing::SchedulingDelay);

impl SchedulingDelay {
    // formal: blocked — Attach the old scheduler and owner observations to the same Pod. | Kubernetes Pod metadata and the Layer 3 ownership check | Pass the original qualifying scheduler condition and check the exact Pod owner before recording its UID and timing. | agent_sandbox::http_tests::observation_tests::readiness_watch_retains_sanitized_delay_after_placement_without_reconnecting
    pub(super) fn pending(
        pod: &Pod,
        config: &AgentSandboxConfig,
        name: &str,
        uid: &str,
    ) -> Option<Self> {
        watch_timing::SchedulingDelay::pending(pod, claim_guard::pending_schedule(pod), |pod| {
            model::owned_pod(pod, config, name, uid)
        })
        .map(Self)
    }
}

pub(super) struct WaitTiming<'a> {
    pub(super) watches: ReadinessWatches<'a>,
    pub(super) outcome: &'static str,
    pub(super) delay: Option<SchedulingDelay>,
    runtime: &'a RuntimeHandle,
    uid: &'a str,
    config: &'a AgentSandboxConfig,
    generation: Option<u64>,
    timing: watch_timing::WaitTiming,
}

impl<'a> WaitTiming<'a> {
    // formal: no decision — Retain the existing Watch and initial diagnostic state for this runtime.
    pub(super) fn new(
        client: &'a AgentSandboxClient,
        runtime: &'a RuntimeHandle,
        name: &'a str,
        uid: &'a str,
        timeout: Duration,
        generation: Option<u64>,
    ) -> Self {
        Self {
            watches: ReadinessWatches::new(&client.sandboxes, &client.pods, name, timeout),
            outcome: "caller_cancelled",
            delay: None,
            runtime,
            uid,
            config: &client.config,
            generation,
            timing: watch_timing::WaitTiming::start(),
        }
    }
}

impl Drop for WaitTiming<'_> {
    // formal: blocked — Publish the same timing evidence when the Watch wait ends. | Kubernetes observations, Tokio time and tracing | Forward both slots and the original readiness, ownership and startup classifications to the recorder. | agent_sandbox::http_tests::observation_tests::readiness_watch_does_not_transfer_delay_to_replacement_or_report_false_as_ready
    fn drop(&mut self) {
        let (member, pod) = self.watches.observations();
        self.timing.record(
            &self.runtime.0,
            self.uid,
            self.generation,
            self.outcome,
            self.delay.as_ref().map(|delay| &delay.0),
            member,
            pod,
            |observed| model::owned_pod(observed, self.config, self.watches.name(), self.uid),
            model::ready,
            |member, pod| claim_guard::unschedulable_condition(member, pod).is_some(),
            claim_guard::terminal_waiting_reason,
        );
    }
}
