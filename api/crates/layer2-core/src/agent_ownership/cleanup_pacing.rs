//! Shared background cleanup pacing; exact-token custody remains in the coordinator.
use super::{Authority, OwnershipCoordinator, OwnershipError, OwnershipToken};
use crate::AgentId;
use cma_operation_runner::ownership::{
    cleanup_history_action, cleanup_replacement_clears, CleanupHistory, CleanupHistoryAction,
    CleanupReplacement,
};
use cma_operation_runner::retry_schedule::{
    Clock, Jitter, MonotonicClock, RandomJitter, RetryPolicy, RetrySchedule,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};

/// Distinguishes an unconfirmed receiver revocation from other handoff errors.
#[derive(Debug)]
pub enum BackgroundHandoffError {
    ReceiverUnavailable(String),
    Ownership(OwnershipError),
}

impl BackgroundHandoffError {
    pub fn into_ownership_error(self) -> OwnershipError {
        match self {
            Self::ReceiverUnavailable(detail) => OwnershipError::Unavailable(detail),
            Self::Ownership(error) => error,
        }
    }
}

struct State {
    schedule: RetrySchedule<AgentId>,
    bindings: BTreeMap<AgentId, CleanupHistory<[u8; 32]>>,
    active: BTreeMap<AgentId, OwnershipToken>,
}

impl State {
    // formal: blocked — Inspect the retained map entry and update the retry schedule and history under the existing lock. | changed_confirmed_binding_can_reset_at_the_same_epoch
    fn recover_replacement(
        &mut self,
        authority: &Authority,
        binding: Option<([u8; 32], bool)>,
        active: bool,
    ) -> bool {
        let id = &authority.token.agent_id;
        let evidence = if let (false, Some((binding, true))) = (active, binding) {
            self.bindings.get(id).map(|old| CleanupReplacement {
                prior_epoch: old.epoch,
                observed_epoch: authority.token.epoch,
                prior_binding: old.binding,
                observed_binding: binding,
                confirmed: true,
            })
        } else {
            None
        };
        if !cleanup_replacement_clears(active, evidence) {
            return false;
        }
        self.clear_history(id);
        true
    }

    // formal: blocked — Remove the matching retry schedule entry before its retained binding. | changed_confirmed_binding_can_reset_at_the_same_epoch
    fn clear_history(&mut self, id: &AgentId) {
        self.schedule.recovered(id);
        self.bindings.remove(id);
    }
}

pub(super) struct CleanupPacing {
    enabled: bool,
    capacity: usize,
    state: Mutex<State>,
}

impl CleanupPacing {
    pub(super) fn new(enabled: bool, capacity: usize) -> Self {
        Self::with_timing(
            enabled,
            capacity,
            Arc::new(MonotonicClock),
            Arc::new(RandomJitter),
        )
    }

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

    // formal: blocked — The registry, pacing lock and retry schedule supply and record the admission. | observation_capacity_and_expiry_never_discard_inflight_attempts
    pub(super) fn begin<'a>(&'a self, authority: &'a Authority) -> Option<Attempt<'a>> {
        if !self.enabled {
            return Some(Attempt {
                pacing: None,
                authority,
                binding: None,
                acknowledged: false,
            });
        }
        let binding = authority.receiver_binding();
        let mut state = self.state.lock().unwrap();
        let id = &authority.token.agent_id;
        if state.active.contains_key(id) || state.active.len() >= self.capacity {
            return None;
        }
        state.recover_replacement(authority, binding, false);
        if !state.schedule.remaining(id).is_zero() {
            return None;
        }
        state.active.insert(id.clone(), authority.token.clone());
        Some(Attempt {
            pacing: Some(self),
            authority,
            binding: binding.map(|(binding, _)| binding),
            acknowledged: false,
        })
    }

    pub(super) fn deferred(&self, id: &AgentId) -> bool {
        if !self.enabled {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        state.active.contains_key(id) || !state.schedule.remaining(id).is_zero()
    }

    fn deferred_ids(&self) -> BTreeSet<AgentId> {
        if !self.enabled {
            return BTreeSet::new();
        }
        let mut state = self.state.lock().unwrap();
        let mut ids: BTreeSet<_> = state.schedule.deferred_keys().cloned().collect();
        ids.extend(state.active.keys().cloned());
        ids
    }

    pub(super) fn receiver_cleanup_completed(&self, id: &AgentId) {
        if self.enabled {
            let mut state = self.state.lock().unwrap();
            state.schedule.recovered(id);
            state.bindings.remove(id);
        }
    }

    // formal: blocked — Read the receiver binding before locking the pacing state. | changed_confirmed_binding_can_reset_at_the_same_epoch
    fn verified_replacement(&self, authority: &Authority) -> bool {
        let Some((binding, true)) = authority.receiver_binding() else {
            return false;
        };
        let mut state = self.state.lock().unwrap();
        let active = state.active.contains_key(&authority.token.agent_id);
        state.recover_replacement(authority, Some((binding, true)), active)
    }
}

pub(super) struct Attempt<'a> {
    pacing: Option<&'a CleanupPacing>,
    authority: &'a Authority,
    binding: Option<[u8; 32]>,
    acknowledged: bool,
}

impl Attempt<'_> {
    pub(super) fn confirmed(&mut self) {
        self.acknowledged = true;
    }
}

impl Drop for Attempt<'_> {
    // formal: blocked — Remove the active slot, apply the history plan and retain the bounded schedule under the lock. | an_acknowledgement_never_clears_a_newer_cleanup_episode
    fn drop(&mut self) {
        let Some(pacing) = self.pacing else {
            return;
        };
        let mut state = pacing.state.lock().unwrap();
        let token = &self.authority.token;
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
        if failures >= 10 {
            drop(state);
            let fields = self.authority.receiver_correlation();
            super::receiver_diagnostics::with_root(|| {
                tracing::warn!(target: super::receiver_diagnostics::TARGET, parent: None,
                    agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
                    instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
                    epoch = token.epoch, stage = "cleanup_pacing", reason = "unconfirmed",
                    failures, retry_after_ms = delay.as_millis() as u64,
                    intervention_required = true, "Ownership receiver cleanup still requires confirmation");
            });
        }
    }
}

impl OwnershipCoordinator {
    /// Observe holds once per discovery pass, before the store applies its page limit.
    pub async fn background_cleanup_holds(&self) -> BTreeSet<AgentId> {
        let mut ids = self.cleanup_pacing.deferred_ids();
        if !ids.is_empty() && self.is_ready() {
            for authority in self.owned().await {
                let id = &authority.token.agent_id;
                if ids.contains(id)
                    && authority.is_current()
                    && self.cleanup_pacing.verified_replacement(&authority)
                {
                    ids.remove(id);
                }
            }
        }
        ids
    }

    /// Advisory only. Public control admission and shutdown drain never consult this.
    pub async fn background_cleanup_deferred(&self, id: &AgentId) -> bool {
        if !self.cleanup_pacing.deferred(id) {
            return false;
        }
        if let Some(authority) = self.local(id).await {
            self.cleanup_pacing.verified_replacement(&authority);
        }
        self.cleanup_pacing.deferred(id)
    }

    /// `false` retains custody for a later audit; it never means release completed.
    pub async fn handoff_background(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, OwnershipError> {
        self.handoff_background_classified(authority)
            .await
            .map_err(BackgroundHandoffError::into_ownership_error)
    }

    pub async fn handoff_background_classified(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, BackgroundHandoffError> {
        if self.contains_failures() {
            return self
                .retirement_background(authority)
                .await
                .map(|result| result.is_some())
                .map_err(BackgroundHandoffError::Ownership);
        }
        let Some(mut attempt) = self.cleanup_pacing.begin(authority) else {
            return Ok(false);
        };
        let result = self
            .handoff(authority, async {
                authority
                    .revoke_transports_with_pauses(self.pause_lookup())
                    .await?;
                attempt.confirmed();
                Ok(())
            })
            .await;
        if result.is_ok() {
            attempt.confirmed();
        }
        // Legacy handoff can return Unavailable from receiver revocation (or
        // its deadline) before the acknowledgement, or from durable release
        // afterward. The attempt records that boundary even without pacing.
        result.map(|()| true).map_err(|error| match error {
            OwnershipError::Unavailable(detail) if !attempt.acknowledged => {
                BackgroundHandoffError::ReceiverUnavailable(detail)
            }
            error => BackgroundHandoffError::Ownership(error),
        })
    }
}

#[cfg(test)]
mod tests;
