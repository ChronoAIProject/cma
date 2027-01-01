//! On-demand requests and recovery of lost live Agent attachments.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentLifecycleStore, SandboxStoreError,
};
use layer2_core::sandbox::AgentRuntimeError;
use layer2_core::AgentId;
use tokio::sync::{broadcast, Notify};
use tokio::time::Instant;

use crate::live_recovery_selection::{
    durable_recovery_fence, live_recovery_attachment, live_recovery_watermark,
    prune_attachment_demand, reconnect_source, reconnect_target_matches, retirement_action,
    AttachmentIdentity, AttachmentSlot, ConnectionEnd, RetirementAction,
};
use crate::missing_recovery::{
    reconciliation_pending, recovery_after_capacity, CapacityObservation, MissingRecovery,
};
use crate::scheduler_pickup::queue_backoff_pending;

const RECOVERY_RETRY_DELAY: Duration = Duration::from_secs(1);
const ON_DEMAND_ATTACHMENT_TTL: Duration = Duration::from_secs(120);

/// Tracks idle `Ready` Agents that an admitted command or interaction actively
/// needs attached, keeping freshly revived dormant slots unmaterialized until
/// demand arrives.
pub struct OnDemandAttachments {
    requested: Mutex<HashMap<AgentId, Instant>>,
    wake: Arc<Notify>,
}

impl OnDemandAttachments {
    // formal: no decision — Initialize the request map and retain the supplied notifier.
    pub fn new(wake: Arc<Notify>) -> Self {
        Self {
            requested: Mutex::new(HashMap::new()),
            wake,
        }
    }

    // formal: core — Prune at the checked threshold before inserting the deadline, then release the lock before waking. | live_recovery_selection::prune_attachment_demand
    pub fn request(&self, agent_id: &AgentId) {
        let now = Instant::now();
        let mut requested = self
            .requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if prune_attachment_demand(requested.len()) {
            requested.retain(|_, until| demand_is_current(now, *until));
        }
        requested.insert(agent_id.clone(), now + ON_DEMAND_ATTACHMENT_TTL);
        drop(requested);
        self.wake.notify_one();
    }

    // formal: core — Read the original deadline through the checked strict clock comparison. | scheduler_pickup::queue_backoff_pending
    pub fn is_requested(&self, agent_id: &AgentId) -> bool {
        let now = Instant::now();
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(agent_id)
            .is_some_and(|until| demand_is_current(now, *until))
    }

    // formal: no decision — Remove the supplied Agent key from the request map.
    pub fn clear(&self, agent_id: &AgentId) {
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(agent_id);
    }
}

// formal: core — Compare the exact remaining duration with the existing strict deadline rule. | scheduler_pickup::queue_backoff_pending
fn demand_is_current(now: Instant, deadline: Instant) -> bool {
    let remaining = deadline
        .checked_duration_since(now)
        .map(|duration| duration.as_nanos());
    queue_backoff_pending(remaining)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAgentAttachmentIdentity {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub runtime_generation: u64,
    pub authority_fence: u64,
    pub nonce: u64,
}

/// Request reconciliation once for a missing command receiver.
// formal: core — Skip the read while the checked request deadline is current. | scheduler_pickup::queue_backoff_pending
pub async fn missing_attachment<F>(
    agent: &AgentId,
    demand: Option<&OnDemandAttachments>,
    schedule: impl FnOnce() -> F,
) where
    F: Future<Output = MissingRecovery>,
{
    // The scoped worker rereads the current Agent and fences the receiver.
    // A retry must not repeat the same recovery reads or extend its TTL.
    if demand.is_some_and(|demand| demand.is_requested(agent)) {
        return;
    }
    let result = schedule().await;
    if reconciliation_pending(result) {
        if let Some(demand) = demand {
            demand.request(agent);
        }
    }
    tracing::info!(target: "cma::sandbox::live_agents::recovery",
        agent_id = %agent, outcome = ?result,
        "Claimed command attachment recovery decision");
}

/// Wait for the scoped worker to publish a receiver after reconciliation.
// formal: core — Schedule before making a demand, then use each wake only to recheck the current recording. | missing_recovery::reconciliation_pending
pub async fn await_missing_attachment<F, R>(
    agent: &AgentId,
    demand: Option<&OnDemandAttachments>,
    wake: Option<&broadcast::Sender<AgentId>>,
    schedule: impl FnOnce() -> F,
    prepare_recheck: impl FnOnce() -> R,
) where
    F: Future<Output = MissingRecovery>,
    R: Fn() -> bool,
{
    let (Some(demand), Some(wake)) = (demand, wake) else {
        return;
    };
    // Subscribe before scheduling so an immediately published receiver cannot be missed.
    let mut events = wake.subscribe();
    if !reconciliation_pending(schedule().await) {
        return;
    }
    demand.request(agent);
    let recording = prepare_recheck();
    loop {
        if recording() {
            return;
        }
        match events.recv().await {
            Err(broadcast::error::RecvError::Closed) => return,
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
        }
    }
}

/// Wait for durable recovery to be eligible for the scoped connection sweep.
// formal: core — Keep the original read retry and bind capacity to the exact eligible retained conversation, generation and fence. | live_recovery_selection::durable_recovery_fence
pub async fn recover<F>(
    store: &dyn AgentLifecycleStore,
    attachment: &LiveAgentAttachmentIdentity,
    next_fence: Option<u64>,
    mut route_capacity: impl FnMut() -> F,
) where
    F: Future<Output = Option<u64>>,
{
    loop {
        let current = match store.get_agent(&attachment.agent_id).await {
            Ok(Some(agent)) => agent,
            Ok(None) => return,
            Err(SandboxStoreError::Unavailable(detail)) => {
                tracing::warn!(target: "cma::sandbox::live_agents::recovery",
                    agent_id = %attachment.agent_id,
                    %detail,
                    "agent connection recovery read is unavailable"
                );
                tokio::time::sleep(RECOVERY_RETRY_DELAY).await;
                continue;
            }
            Err(error) => {
                tracing::error!(target: "cma::sandbox::live_agents::recovery",
                    agent_id = %attachment.agent_id,
                    %error,
                    "agent connection recovery read failed"
                );
                return;
            }
        };
        let Some(candidate) = AgentConnectionRecoveryCandidate::from_agent(&current) else {
            return;
        };
        if !reconnect_target_matches(
            (&attachment.conversation_id, attachment.runtime_generation),
            (&candidate.conversation_id, candidate.runtime_generation),
        )
            // A newer lifecycle claim owns recovery once the previously held work completes.
            || !durable_recovery_fence(
                attachment.authority_fence,
                current.work.next_fence,
                next_fence,
            )
        {
            return;
        }
        let capacity = route_capacity()
            .await
            .map(|expected_revision| CapacityObservation::Ordinary { expected_revision });
        if recovery_after_capacity(current.revision, capacity) == Err(MissingRecovery::Superseded) {
            tokio::task::yield_now().await;
            continue;
        }
        // The scoped connection sweep rediscovers the retained attachment
        // and takes fresh ownership before reconnecting it.
        return;
    }
}

/// Check the retained target before comparing a supplied writer channel.
// formal: core — Check the exact target before reading the optional channel. | live_recovery_selection::reconnect_target_matches
pub fn reconnect_retained(
    expected: (&str, u64),
    retained: (&str, u64),
    writer_matches: impl FnOnce() -> Option<bool>,
) -> Result<ConnectionEnd, AgentRuntimeError> {
    if !reconnect_target_matches(expected, retained) {
        return Err(AgentRuntimeError::StaleGeneration);
    }
    reconnect_source(writer_matches()).ok_or(AgentRuntimeError::StaleGeneration)
}

/// Registry operations supplied while the original lock is held.
pub trait RetirementState {
    fn published(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)>;
    fn staged(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)>;
    fn watermark(&self, agent: &AgentId) -> Option<(u64, u64, bool)>;
    fn fence_recorder(&mut self, attachment: &LiveAgentAttachmentIdentity);
    fn fence_authority(&mut self, attachment: &LiveAgentAttachmentIdentity);
    fn remove_published(&mut self, agent: &AgentId);
    fn remove_staged(&mut self, agent: &AgentId);
}

/// Retire an exact live receipt under the caller's lock and capture any notifier.
// formal: core — Match exact receipts and apply the checked retirement action before selecting the notifier. | live_recovery_selection::retirement_action
pub fn retire<H>(
    state: &mut impl RetirementState,
    attachment: &LiveAgentAttachmentIdentity,
    source: ConnectionEnd,
    read_handler: impl FnOnce() -> Option<H>,
) -> Option<H> {
    let expected = AttachmentIdentity {
        conversation: &attachment.conversation_id,
        generation: attachment.runtime_generation,
        fence: attachment.authority_fence,
        nonce: attachment.nonce,
    };
    let agent = &attachment.agent_id;
    let published = state.published(agent).is_some_and(|(identity, visible)| {
        live_recovery_attachment(expected, identity, AttachmentSlot::Published { visible })
    });
    let opening = !published
        && state.staged(agent).is_some_and(|(identity, activated)| {
            live_recovery_attachment(expected, identity, AttachmentSlot::Staged { activated })
        });
    let current = published
        && live_recovery_watermark(
            attachment.runtime_generation,
            attachment.authority_fence,
            state.watermark(agent),
        );

    match retirement_action(published, opening, current, source) {
        RetirementAction::Keep => None,
        RetirementAction::RemoveStaged => {
            state.fence_authority(attachment);
            state.remove_staged(agent);
            None
        }
        RetirementAction::RemovePublished => {
            state.remove_published(agent);
            None
        }
        RetirementAction::FenceRecorder => {
            state.fence_recorder(attachment);
            state.remove_published(agent);
            read_handler()
        }
        RetirementAction::FenceReconnect => {
            state.fence_authority(attachment);
            state.remove_published(agent);
            read_handler()
        }
    }
}
