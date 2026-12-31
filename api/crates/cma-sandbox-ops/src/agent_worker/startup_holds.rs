//! Advisory process-local suppression for a proved held runtime binding.
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::{AgentId, SandboxId};
use layer3_adapter::{AdapterError, RuntimeStartupProbe};
use tokio::time::Instant;

use crate::review_rules::{keep_hold_entry, startup_admission, HoldState, StartupAdmission};
use crate::rules::{
    closed_admission, directed_probe_lane, hold_has_capacity, hold_observation,
    hold_refresh_current, next_probe_token, refresh_action, release_probe_token,
    resume_delay_millis, same_runtime_identity, serving_releases_hold, startup_binding,
    ClosedAdmission, HoldObservation, RefreshAction,
};

const MAX_HOLDS: usize = 128;
const MAX_REFRESH_PER_SWEEP: usize = 8;
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
const PROBE_SEARCH_INTERVAL: Duration = Duration::from_secs(1);
const PROBE_RESELECTION_DELAY: Duration = Duration::from_secs(3);
const MAX_OBSERVATION_AGE: Duration = Duration::from_secs(2 * 60 * 60);
const RESUME_WINDOW_MILLIS: u64 = 30_000;

#[derive(Clone, PartialEq, Eq)]
pub struct Binding {
    runtime_id: String,
    generation: u64,
    process: String,
    status: SandboxStatus,
    credential_delivered: bool,
}

impl Binding {
    // formal: core — Legacy Sandbox aggregate projection and String cloning supply the proved binding admission | rules::startup_binding
    pub fn current(sandbox: &Sandbox) -> Option<Self> {
        let runtime = sandbox.runtime.as_ref()?;
        let generation = startup_binding(
            &runtime.runtime_id,
            runtime.boot_id.as_deref(),
            runtime.provision_generation,
        )?;
        Some(Self {
            runtime_id: runtime.runtime_id.clone(),
            generation,
            process: runtime.boot_id.as_ref()?.clone(),
            status: sandbox.status,
            credential_delivered: sandbox.credential.delivered,
        })
    }

    // formal: core — Adapter probe and legacy ID projection supply the exact identity operands | rules::same_runtime_identity
    fn accepts(&self, sandbox_id: &SandboxId, probe: &RuntimeStartupProbe) -> bool {
        same_runtime_identity(
            sandbox_id.as_str(),
            &self.runtime_id,
            self.generation,
            &probe.sandbox_id,
            probe.runtime.as_str(),
            probe.generation,
        )
    }
}

#[derive(Default)]
pub struct StartupHolds {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    entries: BTreeMap<SandboxId, Entry>,
    next_token: u64,
    probe_turn: bool,
}

struct Entry {
    binding: Binding,
    observed_at: Instant,
    refresh_at: Instant,
    state: EntryState,
}

enum EntryState {
    Closed {
        probe_at: Instant,
        reselect_at: Instant,
        next_search_at: Instant,
        permit: Option<u64>,
    },
    Resuming {
        since: Instant,
    },
}

pub struct Refresh {
    pub id: SandboxId,
    binding: Binding,
    observed_at: Instant,
}

pub struct Discovery {
    pub excluded: BTreeSet<SandboxId>,
    pub probe: Option<SandboxId>,
}

pub enum Admission<'a> {
    Proceed,
    Probe(ProbePermit<'a>),
    Hold,
}

pub struct ProbePermit<'a> {
    owner: &'a StartupHolds,
    sandbox: SandboxId,
    agent: AgentId,
    token: u64,
}

impl StartupHolds {
    // formal: blocked — Poisoned Mutex recovery and tracing boundary | public_unheld_startup_cache_does_not_suppress_any_agent
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| {
            tracing::error!(target: "cma::sandbox::agent_worker::startup_holds","agent startup hold cache was poisoned");
            error.into_inner()
        })
    }

    // formal: blocked — Mutex and BTreeMap cardinality observation | public_unheld_startup_cache_does_not_suppress_any_agent
    pub fn pending(&self) -> bool {
        !self.lock().entries.is_empty()
    }

    // formal: blocked — Mutex and BTreeMap lookup | public_unheld_startup_cache_does_not_suppress_any_agent
    pub fn holds(&self, id: &SandboxId) -> bool {
        self.lock().entries.contains_key(id)
    }

    // formal: core — Adapter result and probe type gate the observation; exact binding qualification is proved | rules::same_runtime_identity
    pub fn observe<T>(
        &self,
        sandbox: &Sandbox,
        started: Instant,
        result: &Result<T, AdapterError>,
        now: Instant,
    ) {
        let Some(binding) = Binding::current(sandbox) else {
            return;
        };
        match result {
            Ok(_) => self.observe_serving(&sandbox.id, &binding, started, now),
            Err(AdapterError::RuntimeStartupHold(failure)) => {
                let Some(probe) = failure.probe() else {
                    return;
                };
                if binding.accepts(&sandbox.id, probe) {
                    self.observe_hold(&sandbox.id, binding, started, probe.next_probe_at, now);
                }
            }
            Err(_) => {}
        }
    }

    // formal: core — Mutex/BTreeMap effects, Tokio Instant, and telemetry; stale, extension and capacity decisions use the proved rules | rules::hold_observation
    fn observe_hold(
        &self,
        id: &SandboxId,
        binding: Binding,
        observed_at: Instant,
        probe_at: Instant,
        now: Instant,
    ) {
        let mut state = self.lock();
        if let Some(entry) = state.entries.get_mut(id) {
            match hold_observation(
                entry.observed_at > observed_at,
                entry.binding == binding,
                matches!(entry.state, EntryState::Closed { .. }),
            ) {
                HoldObservation::Stale => return,
                HoldObservation::Extend => {
                    if let EntryState::Closed {
                        probe_at: previous, ..
                    } = &mut entry.state
                    {
                        *previous = (*previous).max(probe_at);
                        entry.observed_at = observed_at;
                        return;
                    }
                }
                HoldObservation::Replace => {}
            }
        } else if !hold_has_capacity(state.entries.len(), MAX_HOLDS) {
            metrics::counter!("cma_agent_runtime_startup_hold_overflow_total").increment(1);
            return;
        }
        state.entries.insert(
            id.clone(),
            Entry {
                binding,
                observed_at,
                refresh_at: now + REFRESH_INTERVAL,
                state: EntryState::Closed {
                    probe_at,
                    reselect_at: now,
                    next_search_at: now,
                    permit: None,
                },
            },
        );
        state.publish_active();
        tracing::warn!(target: "cma::sandbox::agent_worker::startup_holds",parent: None, sandbox_id = %id, "Agent sibling work held after runtime startup failures");
    }

    // formal: core — Mutex/BTreeMap and Tokio Instant project the observed binding and clock order | rules::serving_releases_hold
    fn observe_serving(&self, id: &SandboxId, binding: &Binding, started: Instant, now: Instant) {
        let mut state = self.lock();
        let Some(entry) = state.entries.get_mut(id) else {
            return;
        };
        if serving_releases_hold(
            entry.binding == *binding,
            started >= entry.observed_at,
            matches!(entry.state, EntryState::Closed { .. }),
        ) {
            entry.resume(binding.clone(), now);
            state.publish_active();
            tracing::warn!(target: "cma::sandbox::agent_worker::startup_holds",parent: None, sandbox_id = %id, "Agent sibling work released after serving proof");
        }
    }

    // formal: blocked — Mutex/BTreeMap retention, sort by Tokio Instant, and iterator selection of the first eight refreshes | public_unheld_startup_cache_does_not_suppress_any_agent
    pub fn refresh_candidates(&self, now: Instant) -> Vec<Refresh> {
        let mut state = self.lock();
        let previous = state.entries.len();
        state.entries.retain(|_, entry| entry.keep(now));
        if state.entries.len() != previous {
            state.publish_active();
        }
        let mut candidates: Vec<_> = state
            .entries
            .iter_mut()
            .filter(|(_, entry)| entry.refresh_at <= now)
            .collect();
        candidates.sort_by_key(|(_, entry)| entry.refresh_at);
        candidates
            .into_iter()
            .take(MAX_REFRESH_PER_SWEEP)
            .map(|(id, entry)| {
                entry.refresh_at = now + REFRESH_INTERVAL;
                Refresh {
                    id: id.clone(),
                    binding: entry.binding.clone(),
                    observed_at: entry.observed_at,
                }
            })
            .collect()
    }

    // formal: core — Mutex/BTreeMap and Tokio Instant supply the exact returned entry and observation comparison | rules::hold_refresh_current
    pub fn refreshed(&self, refresh: Refresh, current: Option<Binding>, now: Instant) {
        let mut state = self.lock();
        let Some(entry) = state.entries.get(&refresh.id) else {
            return;
        };
        if hold_refresh_current(
            entry.binding == refresh.binding,
            entry.observed_at == refresh.observed_at,
        ) {
            state.refresh_binding(&refresh.id, current, now);
        }
    }

    // formal: blocked — Mutex/BTreeMap, Tokio Instant and iterator minimum select the due candidate; the one-item lane rule is proved, collection traversal remains open | public_unheld_startup_cache_does_not_suppress_any_agent
    pub fn discovery(&self, now: Instant, limit: u16) -> Discovery {
        let mut state = self.lock();
        let excluded = state
            .entries
            .iter()
            .filter(|(_, entry)| matches!(entry.state, EntryState::Closed { .. }))
            .map(|(id, _)| id.clone())
            .collect();
        let mut probe = state
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                entry
                    .wake_at()
                    .filter(|wake| *wake <= now)
                    .map(|wake| (wake, id))
            })
            .min_by_key(|(wake, _)| *wake)
            .map(|(_, id)| id.clone());
        // A one-item page alternates between the directed probe and ordinary
        // work when both lanes need capacity.
        let (turn, select) = directed_probe_lane(limit, probe.is_some(), state.probe_turn);
        state.probe_turn = turn;
        if !select {
            probe = None;
        }
        if let Some(id) = &probe {
            if let Some(Entry {
                state: EntryState::Closed { next_search_at, .. },
                ..
            }) = state.entries.get_mut(id)
            {
                *next_search_at = now + PROBE_SEARCH_INTERVAL;
            }
        }
        Discovery { excluded, probe }
    }

    // formal: blocked — Mutex/BTreeMap and Tokio Instant minimum across retained entries | public_unheld_startup_cache_does_not_suppress_any_agent
    pub fn next_probe(&self) -> Option<Instant> {
        self.lock()
            .entries
            .values()
            .filter_map(Entry::wake_at)
            .min()
    }

    // formal: core — Mutex/BTreeMap and Tokio Instant supply the exact absent, closed and resuming hold facts and probe decision | review_rules::startup_admission
    pub fn admit_startup(
        &self,
        id: &SandboxId,
        agent: &AgentId,
        binding: Option<Binding>,
        existing: Option<&ProbePermit<'_>>,
        now: Instant,
        may_start_probe: bool,
    ) -> Admission<'_> {
        let mut state = self.lock();
        state.refresh_binding(id, binding, now);
        let token = state.next_token;
        let hold_state = match state.entries.get(id).map(|entry| &entry.state) {
            None => HoldState::Absent,
            Some(EntryState::Resuming { since }) => HoldState::Resuming {
                ready: now >= *since + resume_delay(agent),
            },
            Some(EntryState::Closed {
                probe_at,
                reselect_at,
                permit,
                ..
            }) => {
                let decision = match closed_admission(
                    id.as_str(),
                    agent.as_str(),
                    existing.map(|held| (held.sandbox.as_str(), held.agent.as_str(), held.token)),
                    *permit,
                    may_start_probe,
                    now >= *probe_at,
                    now >= *reselect_at,
                ) {
                    ClosedAdmission::Proceed => StartupAdmission::Proceed,
                    ClosedAdmission::Hold => StartupAdmission::Hold,
                    ClosedAdmission::Probe => StartupAdmission::Probe,
                };
                HoldState::Closed { decision }
            }
        };
        match startup_admission(hold_state) {
            StartupAdmission::Proceed => Admission::Proceed,
            StartupAdmission::Hold => Admission::Hold,
            StartupAdmission::Probe => {
                let Some(Entry {
                    state: EntryState::Closed { permit, .. },
                    ..
                }) = state.entries.get_mut(id)
                else {
                    unreachable!("only a closed hold admits a probe");
                };
                let (reserved, next) = next_probe_token(token);
                *permit = Some(reserved);
                state.next_token = next;
                Admission::Probe(ProbePermit {
                    owner: self,
                    sandbox: id.clone(),
                    agent: agent.clone(),
                    token: reserved,
                })
            }
        }
    }
}

impl State {
    // formal: blocked — Mutex-held map traversal and floating-point metric projection | public_unheld_startup_cache_does_not_suppress_any_agent
    fn publish_active(&self) {
        let count = self
            .entries
            .values()
            .filter(|entry| matches!(entry.state, EntryState::Closed { .. }))
            .count();
        metrics::gauge!("cma_agent_runtime_startup_holds_active").set(count as f64);
    }

    // formal: core — BTreeMap mutation and clock-derived resumed entry apply the proved binding transition | rules::refresh_action
    fn refresh_binding(&mut self, id: &SandboxId, current: Option<Binding>, now: Instant) {
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        match refresh_action(current.as_ref().map(|current| entry.binding == *current)) {
            RefreshAction::Keep => {}
            RefreshAction::Resume => {
                if let Some(current) = current {
                    entry.resume(current, now);
                    self.publish_active();
                    tracing::warn!(target: "cma::sandbox::agent_worker::startup_holds", parent: None, sandbox_id = %id, "Agent sibling work released after runtime binding changed");
                }
            }
            RefreshAction::Remove => {
                self.entries.remove(id);
                self.publish_active();
            }
        }
    }
}

impl Entry {
    // formal: blocked — Tokio Instant max over three deadlines and opaque entry state | public_unheld_startup_cache_does_not_suppress_any_agent
    fn wake_at(&self) -> Option<Instant> {
        match self.state {
            EntryState::Closed {
                probe_at,
                reselect_at,
                next_search_at,
                permit: None,
            } => Some(probe_at.max(reselect_at).max(next_search_at)),
            _ => None,
        }
    }

    // formal: core — Tokio Instant expiry comparison supplies separate closed and resume deadlines to the proved retention decision | review_rules::keep_hold_entry
    fn keep(&self, now: Instant) -> bool {
        match self.state {
            EntryState::Closed { permit, .. } => keep_hold_entry(
                false,
                permit.is_some(),
                permit.is_none() && now < self.observed_at + MAX_OBSERVATION_AGE,
                false,
            ),
            EntryState::Resuming { since } => keep_hold_entry(
                true,
                false,
                false,
                now < since + Duration::from_millis(RESUME_WINDOW_MILLIS),
            ),
        }
    }

    // formal: no decision — Assign supplied binding and clock sample and set the fixed resumption tag
    fn resume(&mut self, binding: Binding, now: Instant) {
        self.binding = binding;
        self.observed_at = now;
        self.state = EntryState::Resuming { since: now };
    }
}

impl Drop for ProbePermit<'_> {
    // formal: core — Mutex, BTreeMap and clock effects perform the token-checked release | rules::release_probe_token
    fn drop(&mut self) {
        let mut state = self.owner.lock();
        if let Some(entry) = state.entries.get_mut(&self.sandbox) {
            if let EntryState::Closed {
                reselect_at,
                permit,
                ..
            } = &mut entry.state
            {
                if release_probe_token(*permit, self.token) {
                    *permit = None;
                    *reselect_at = Instant::now() + PROBE_RESELECTION_DELAY;
                }
            }
        }
    }
}

// formal: core — DefaultHasher and Duration convert a stable Agent hash to the proved stagger | rules::resume_delay_millis
fn resume_delay(agent: &AgentId) -> Duration {
    let mut hasher = DefaultHasher::new();
    agent.hash(&mut hasher);
    Duration::from_millis(resume_delay_millis(hasher.finish()))
}

#[cfg(test)]
mod tests;
