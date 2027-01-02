//! Admission and result handling for background receiver cleanup.

use super::OwnershipToken;
use crate::receiver::HandoffFailure;
use crate::ownership::{
    cleanup_history_action, cleanup_replacement_clears, lease_span_exceeds_minimum, CleanupHistory,
    CleanupHistoryAction, CleanupReplacement,
};
use crate::retry_schedule::{
    Clock, Jitter, MonotonicClock, RandomJitter, RetryPolicy, RetrySchedule,
};
use cma_sandbox_domain::ownership::OwnershipError;
use cma_types::AgentId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_pacing_spec.rs");

/// Distinguishes an unconfirmed receiver revocation from other handoff errors.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum BackgroundHandoffError {
    ReceiverUnavailable(String),
    Ownership(OwnershipError),
}

impl BackgroundHandoffError {
    // Rule — Return the underlying ownership error exactly. A receiver-specific unavailable error keeps its full reason.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures background_handoff_ownership_error(self, result)))]
    pub fn into_ownership_error(self) -> OwnershipError {
        match self {
            Self::ReceiverUnavailable(detail) => OwnershipError::Unavailable(detail),
            Self::Ownership(error) => error,
        }
    }
}

// Rule — Only an unavailable result before the receiver acknowledgement is a receiver failure. Every other error retains its original ownership classification and payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures background_handoff_error_result(acknowledged, error, result)))]
pub fn background_handoff_error(
    acknowledged: bool,
    error: OwnershipError,
) -> BackgroundHandoffError {
    match error {
        OwnershipError::Unavailable(detail) if !acknowledged => {
            BackgroundHandoffError::ReceiverUnavailable(detail)
        }
        error => BackgroundHandoffError::Ownership(error),
    }
}

/// Preserve the original failure and sample release policy only for an unavailable release.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_retry_evidence_result(error, result)))]
pub fn handoff_retry_evidence(error: BackgroundHandoffError) -> (HandoffFailure, bool) {
    match error {
        BackgroundHandoffError::ReceiverUnavailable(detail) => {
            (HandoffFailure::ReceiverUnavailable(detail), false)
        }
        BackgroundHandoffError::Ownership(error) => {
            let sample_release_policy = matches!(error, OwnershipError::Unavailable(_));
            (HandoffFailure::Ownership(error), sample_release_policy)
        }
    }
}

/// The acknowledged Agent is eligible for advisory history cleanup only while pacing is enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_history_agent_result(enabled, agent, result)))]
pub fn cleanup_history_agent<Agent>(enabled: bool, agent: &Agent) -> Option<&Agent> {
    if enabled { Some(agent) } else { None }
}

// Rule — Admit a background cleanup attempt exactly when the Agent has no active cleanup and the process has a spare cleanup slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_attempt_slot_result(agent_active, active_count, capacity, result)))]
pub fn cleanup_attempt_slot(agent_active: bool, active_count: usize, capacity: usize) -> bool {
    !agent_active && active_count < capacity
}

/// The next observation or final disposition of the cleanup pacing state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CleanupDeferral {
    Disabled,
    ReadActive,
    ReadCooldown,
    Deferred,
    Due,
}

// Rule — Disabled pacing needs no observation. Active cleanup defers immediately. Inactive cleanup defers only for a strictly positive cooldown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_deferral_result(enabled, active, cooldown_ns, result)))]
pub fn cleanup_deferral(
    enabled: bool,
    active: Option<bool>,
    cooldown_ns: Option<u128>,
) -> CleanupDeferral {
    if !enabled {
        return CleanupDeferral::Disabled;
    }
    match active {
        None => CleanupDeferral::ReadActive,
        Some(true) => CleanupDeferral::Deferred,
        Some(false) => match cooldown_ns {
            None => CleanupDeferral::ReadCooldown,
            Some(remaining) if lease_span_exceeds_minimum(remaining, 0) => CleanupDeferral::Deferred,
            Some(_) => CleanupDeferral::Due,
        },
    }
}

// Rule — An unsettled cleanup first requests intervention after ten failures, and continues to request it on further failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_intervention_result(failures, result)))]
pub fn cleanup_intervention_required(failures: u32) -> bool {
    failures >= 10
}

// Rule — Only a confirmed receiver observation carries a binding that can trigger a history check, and it carries that exact binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_cleanup_binding_result(observation, result)))]
pub fn confirmed_cleanup_binding<Binding: Copy>(
    observation: Option<(Binding, bool)>,
) -> Option<Binding> {
    match observation {
        Some((binding, true)) => Some(binding),
        _ => None,
    }
}

/// Evidence and diagnostics supplied by the exact local authority for a cleanup attempt.
pub trait CleanupAuthority: Send + Sync {
    /// Return the immutable token of this authority for the lifetime of an attempt.
    fn token(&self) -> &OwnershipToken;
    fn receiver_binding(&self) -> Option<([u8; 32], bool)>;
    fn report_unconfirmed_cleanup(&self, failures: u32, delay: Duration);
}

struct State {
    schedule: RetrySchedule<AgentId>,
    bindings: BTreeMap<AgentId, CleanupHistory<[u8; 32]>>,
    active: BTreeMap<AgentId, OwnershipToken>,
}

impl State {
    // formal: blocked — Inspect the retained map under the pacing lock and apply confirmed_cleanup_binding and cleanup_replacement_clears before removing history. | changed_confirmed_binding_can_reset_at_the_same_epoch
    fn recover_replacement(
        &mut self,
        token: &OwnershipToken,
        binding: Option<([u8; 32], bool)>,
        active: bool,
    ) -> bool {
        let id = &token.agent_id;
        let evidence = confirmed_cleanup_binding(binding).and_then(|binding| {
            self.bindings.get(id).map(|old| CleanupReplacement {
                prior_epoch: old.epoch,
                observed_epoch: token.epoch,
                prior_binding: old.binding,
                observed_binding: binding,
                confirmed: true,
            })
        });
        if !cleanup_replacement_clears(active, evidence) {
            return false;
        }
        self.clear_history(id);
        true
    }

    // formal: no decision — Remove the requested key from the two maps in order.
    fn clear_history(&mut self, id: &AgentId) {
        self.schedule.recovered(id);
        self.bindings.remove(id);
    }
}

pub struct CleanupPacing {
    enabled: bool,
    capacity: usize,
    state: Mutex<State>,
}

impl CleanupPacing {
    // formal: no decision — Construct pacing with the production Tokio clock and jitter port.
    pub fn new(enabled: bool, capacity: usize) -> Self {
        Self::with_timing(
            enabled,
            capacity,
            Arc::new(MonotonicClock),
            Arc::new(RandomJitter),
        )
    }

    // formal: no decision — Store the supplied configuration and create the empty synchronized pacing state.
    fn with_timing(
        enabled: bool,
        capacity: usize,
        clock: Arc<dyn Clock>,
        jitter: Arc<dyn Jitter>,
    ) -> Self {
        Self {
            enabled,
            capacity,
            state: Mutex::new(State {
                schedule: RetrySchedule::new(
                    capacity,
                    RetryPolicy {
                        initial: Duration::from_secs(3),
                        maximum: Duration::from_secs(60),
                        retention: Duration::from_secs(300),
                    },
                    clock,
                    jitter,
                ),
                bindings: BTreeMap::new(),
                active: BTreeMap::new(),
            }),
        }
    }

    // formal: blocked — Use cleanup_deferral before observing the receiver or taking the pacing lock. Then apply cleanup_attempt_slot and the exact cooldown to the tracked attempt. | observation_capacity_and_expiry_never_discard_inflight_attempts
    pub fn begin<'a>(&'a self, authority: &'a dyn CleanupAuthority) -> Option<Attempt<'a>> {
        if matches!(cleanup_deferral(self.enabled, None, None), CleanupDeferral::Disabled) {
            return Some(Attempt {
                pacing: None,
                authority,
                binding: None,
                acknowledged: false,
            });
        }
        let binding = authority.receiver_binding();
        let mut state = self.state.lock().unwrap();
        let token = authority.token();
        let id = &token.agent_id;
        if !cleanup_attempt_slot(
            state.active.contains_key(id),
            state.active.len(),
            self.capacity,
        ) {
            return None;
        }
        state.recover_replacement(token, binding, false);
        if lease_span_exceeds_minimum(state.schedule.remaining(id).as_nanos(), 0) {
            return None;
        }
        state.active.insert(id.clone(), token.clone());
        Some(Attempt {
            pacing: Some(self),
            authority,
            binding: binding.map(|(binding, _)| binding),
            acknowledged: false,
        })
    }

    // formal: blocked — Use cleanup_deferral before taking the lock, after the active Agent lookup, and after the requested retry-clock sample. | observation_capacity_and_expiry_never_discard_inflight_attempts
    pub fn deferred(&self, id: &AgentId) -> bool {
        if matches!(cleanup_deferral(self.enabled, None, None), CleanupDeferral::Disabled) {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        let active = Some(state.active.contains_key(id));
        let result = match cleanup_deferral(self.enabled, active, None) {
            CleanupDeferral::ReadCooldown => cleanup_deferral(
                self.enabled, active, Some(state.schedule.remaining(id).as_nanos()),
            ),
            observed => observed,
        };
        matches!(result, CleanupDeferral::Deferred)
    }

    // formal: blocked — Use cleanup_deferral before taking the mutex, then take the union of the schedule's deferred keys and the active map keys. | observation_capacity_and_expiry_never_discard_inflight_attempts
    pub fn deferred_ids(&self) -> BTreeSet<AgentId> {
        if matches!(cleanup_deferral(self.enabled, None, None), CleanupDeferral::Disabled) {
            return BTreeSet::new();
        }
        let mut state = self.state.lock().unwrap();
        let mut ids: BTreeSet<_> = state.schedule.deferred_keys().cloned().collect();
        ids.extend(state.active.keys().cloned());
        ids
    }

    // formal: core — Clear the exact acknowledged Agent history under the pacing lock. | agent_ownership::cleanup_pacing::cleanup_history_agent
    pub fn receiver_cleanup_completed(&self, id: &AgentId) {
        if let Some(agent) = cleanup_history_agent(self.enabled, id) {
            let mut state = self.state.lock().unwrap();
            state.clear_history(agent);
        }
    }

    // formal: blocked — Use confirmed_cleanup_binding on the receiver sample before locking the pacing state and applying cleanup_replacement_clears through recover_replacement. | changed_confirmed_binding_can_reset_at_the_same_epoch
    pub fn verified_replacement(&self, authority: &dyn CleanupAuthority) -> bool {
        let Some(binding) = confirmed_cleanup_binding(authority.receiver_binding()) else {
            return false;
        };
        let mut state = self.state.lock().unwrap();
        let token = authority.token();
        let active = state.active.contains_key(&token.agent_id);
        state.recover_replacement(token, Some((binding, true)), active)
    }
}

pub struct Attempt<'a> {
    pacing: Option<&'a CleanupPacing>,
    authority: &'a dyn CleanupAuthority,
    binding: Option<[u8; 32]>,
    acknowledged: bool,
}

impl Attempt<'_> {
    // formal: no decision — Record the acknowledgement received by the caller.
    pub fn confirmed(&mut self) {
        self.acknowledged = true;
    }

    // formal: no decision — Read the acknowledgement of this exact attempt.
    pub fn acknowledged(&self) -> bool {
        self.acknowledged
    }
}

impl Drop for Attempt<'_> {
    // formal: blocked — Apply cleanup_history_action under the pacing lock, then report cleanup_intervention_required after releasing the lock. | an_acknowledgement_never_clears_a_newer_cleanup_episode
    fn drop(&mut self) {
        let Some(pacing) = self.pacing else {
            return;
        };
        let mut state = pacing.state.lock().unwrap();
        let token = self.authority.token();
        let id = &token.agent_id;
        state.active.remove(id);
        let prior = if self.acknowledged || self.binding.is_some() {
            state.bindings.get(id).copied()
        } else {
            None
        };
        let history =
            match cleanup_history_action(self.acknowledged, self.binding, token.epoch, prior) {
                CleanupHistoryAction::Preserve => return,
                CleanupHistoryAction::Clear => {
                    state.clear_history(id);
                    return;
                }
                CleanupHistoryAction::RecordFailure(history) => history,
            };
        let (failures, delay) = state.schedule.failed(id.clone());
        state.bindings.insert(id.clone(), history);
        let keys: Vec<_> = state.bindings.keys().cloned().collect();
        for key in keys {
            if !state.schedule.contains(&key) {
                state.bindings.remove(&key);
            }
        }
        // Keep the existing pacing signal joinable without recording payloads.
        if cleanup_intervention_required(failures) {
            drop(state);
            self.authority.report_unconfirmed_cleanup(failures, delay);
        }
    }
}

#[cfg(test)]
mod tests;
