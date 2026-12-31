//! Receiver retirement timing and ownership cleanup.

use crate::agent_ownership::{Authority, OwnershipCoordinator, OwnershipError, OwnershipToken, RetirementIntent};
use crate::ownership::{same_owner, OwnerIdentity};
use crate::receiver::{
    cooperative_retirement_eligible, receiver_retry_batch, retirement_grace_elapsed,
    retirement_timer_action, PresentReceiver, RetirementTimerAction, RETRIES_PER_PASS,
};
use crate::receiver_maintenance::{cooperative_handoff_blocked, inactive_retirement_eligible};
use crate::retirement::{inactive_handoff, InactiveHandoff, InactiveRetirementPort};
use cma_types::AgentId;
use futures_util::{stream, StreamExt};
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{atomic::{AtomicUsize, Ordering}, Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("containment_spec.rs");

/// Rule — Retain a timer only when an observed owner has the same Agent, instance, epoch and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures retain_retirement_timer_result(owner, observed, retain)))]
pub fn retain_retirement_timer(owner: OwnerIdentity<'_>, observed: &[OwnerIdentity<'_>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall |i: int| 0 <= i < index ==> !crate::ownership::owner_identity_result(#[trigger] observed@[i], owner, true),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        if same_owner(observed[index], owner) {
            return true;
        }
        index += 1;
    }
    false
}

#[derive(Default)]
pub struct IntentTimes {
    entries: BTreeMap<AgentId, Timers>,
}

struct Timers {
    token: OwnershipToken,
    cooperative: Option<Instant>,
    inactive: Option<Instant>,
}

impl IntentTimes {
    // formal: core — Read the runtime authority, then carry the timer action through the token map and the given Tokio clock. | receiver::retirement_timer_action
    pub fn eligible(
        &mut self,
        authority: &Authority,
        intent: RetirementIntent,
        observed: bool,
        clock: fn() -> Instant,
    ) -> bool {
        match retirement_timer_action(authority.is_current(), observed) {
            RetirementTimerAction::Preserve => false,
            RetirementTimerAction::Clear => {
                *self.timer(&authority.token, intent) = None;
                false
            }
            RetirementTimerAction::Measure => {
                let timer = self.timer(&authority.token, intent);
                let started = *timer.get_or_insert_with(clock);
                retirement_grace_elapsed(clock().saturating_duration_since(started).as_secs())
            }
        }
    }

    // formal: core — Replace both timers only after the exact owner changes. | ownership::same_owner
    fn timer(&mut self, token: &OwnershipToken, intent: RetirementIntent) -> &mut Option<Instant> {
        let timers = self
            .entries
            .entry(token.agent_id.clone())
            .or_insert_with(|| Timers::new(token));
        if !same_owner(timers.token.identity(), token.identity()) {
            *timers = Timers::new(token);
        }
        match intent {
            RetirementIntent::Cooperative => &mut timers.cooperative,
            RetirementIntent::Inactive => &mut timers.inactive,
        }
    }

    // formal: no decision — Read the owner whose timers are kept for the Agent.
    pub fn timed_owner(&self, id: &AgentId) -> Option<&OwnershipToken> {
        self.entries.get(id).map(|entry| &entry.token)
    }

    // formal: core — Remove timing only for the exact completed owner. | ownership::same_owner
    pub fn remove(&mut self, token: &OwnershipToken) {
        let Some(entry) = self.entries.get(&token.agent_id) else {
            return;
        };
        if same_owner(entry.token.identity(), token.identity()) {
            self.entries.remove(&token.agent_id);
        }
    }

    // formal: core — Remove only entries the checked ownership set does not retain. | containment::retain_retirement_timer
    pub fn retain(&mut self, owned: &[Arc<Authority>]) {
        let observed: Vec<_> = owned
            .iter()
            .map(|authority| authority.token.identity())
            .collect();
        let mut removed = Vec::new();
        for (agent_id, entry) in &self.entries {
            if !retain_retirement_timer(entry.token.identity(), &observed) {
                removed.push(agent_id.clone());
            }
        }
        for agent_id in removed {
            self.entries.remove(&agent_id);
        }
    }
}

impl Timers {
    // formal: no decision — Initialize both timers for the supplied token.
    fn new(token: &OwnershipToken) -> Self {
        Self {
            token: token.clone(),
            cooperative: None,
            inactive: None,
        }
    }
}

/// Evaluate a live cooperative candidate or the elapsed absence of an Agent.
/// The inner option is the active turn of a present Agent.
// formal: core — Use the timer sample first and recheck present authority before observing active work. | receiver::cooperative_retirement_eligible
pub fn cooperative_eligibility(
    timing: &Mutex<IntentTimes>,
    authority: &Authority,
    active_turn: Option<Option<u64>>,
) -> bool {
    let missing_elapsed = {
        let mut timers = timing.lock().unwrap();
        IntentTimes::eligible(
            &mut *timers,
            authority,
            RetirementIntent::Cooperative,
            active_turn.is_none(),
            Instant::now,
        )
    };
    let present = active_turn.map(|turn| {
        let current = authority.is_current();
        PresentReceiver {
            current,
            work_blocked: current && cooperative_handoff_blocked(authority.active_work_count(), turn),
        }
    });
    cooperative_retirement_eligible(missing_elapsed, present)
}

/// The effects admitted after checking an observed candidate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementStart {
    Keep,
    Inactive,
    ReleaseDisplacedThenCooperate,
}

/// Cooperative retirement first settles a displaced operation lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_start_result(eligible, intent, result)))]
pub fn retirement_start(eligible: bool, intent: RetirementIntent) -> RetirementStart {
    if !eligible {
        return RetirementStart::Keep;
    }
    match intent {
        RetirementIntent::Inactive => RetirementStart::Inactive,
        RetirementIntent::Cooperative => RetirementStart::ReleaseDisplacedThenCooperate,
    }
}

pub trait ContainmentRetirementPort: InactiveRetirementPort<Authority = Authority> {
    fn cooperative_eligible(
        &self,
        authority: &Authority,
        agent: Option<&Self::AgentSnapshot>,
    ) -> bool;

    fn release_displaced(
        &self,
        authority: &Authority,
        agent: Option<&Self::AgentSnapshot>,
    ) -> impl Future<Output = ()> + Send;
}

// formal: core — Detach a cancelled owner, await its background retirement and apply the exact handoff answer to its timing. | retirement::inactive_handoff
async fn settle_cancelled<Port: ContainmentRetirementPort>(
    port: &Port,
    coordinator: &OwnershipCoordinator,
    authority: Arc<Authority>,
) {
    port.detach_owner(&authority);
    let receipt = coordinator.retirement_background(&authority).await;
    match inactive_handoff(receipt.map(|settlement| settlement.is_some())) {
        InactiveHandoff::ClearTiming => port.clear_timing(&authority),
        InactiveHandoff::KeepTiming => {}
        InactiveHandoff::Contain(error) => authority.log_retirement_pending(&error),
    }
}

// formal: core — Read the Agent of a current owner within its deadline, apply the exact selected start and detach only after admission. | containment::retirement_start
async fn inspect_retirement<Port: ContainmentRetirementPort>(
    port: &Port,
    authority: Arc<Authority>,
    intent: RetirementIntent,
) {
    if !authority.is_current() {
        return;
    }
    let observed = tokio::time::timeout(
        Duration::from_secs(2),
        port.read_agent(port.agent_id(&authority)),
    )
    .await;
    let Ok(Ok(agent)) = observed else {
        return;
    };
    let eligible = match intent {
        RetirementIntent::Inactive => {
            let inactive = agent
                .as_ref()
                .is_none_or(|agent| inactive_retirement_eligible(port.retirement_facts(agent)));
            port.retirement_due(&authority, inactive)
        }
        RetirementIntent::Cooperative => port.cooperative_eligible(&authority, agent.as_ref()),
    };
    let intent = match retirement_start(eligible, intent) {
        RetirementStart::Keep => return,
        RetirementStart::Inactive => RetirementIntent::Inactive,
        RetirementStart::ReleaseDisplacedThenCooperate => {
            port.release_displaced(&authority, agent.as_ref()).await;
            RetirementIntent::Cooperative
        }
    };
    match authority.begin_retirement(intent) {
        Ok(()) => port.detach_owner(&authority),
        Err(error) => authority.log_retirement_pending(&error),
    }
}

// formal: core — Advance the cursor and visit the exact rotating batch of owners, followed by the hinted ones. | receiver::receiver_retry_batch
async fn discover_retirements<Port: ContainmentRetirementPort>(
    port: &Port,
    owned: &[Arc<Authority>],
    cursor: &AtomicUsize,
    hints: Vec<Arc<Authority>>,
) {
    let cursor = cursor.fetch_add(RETRIES_PER_PASS, Ordering::Relaxed);
    let ordered = receiver_retry_batch(cursor, owned.len())
        .into_iter()
        .flat_map(|plan| {
            let (earlier, later) = owned.split_at(plan.start);
            later.iter().chain(earlier).take(plan.count)
        });
    // Collected before the first await, so the future borrows no list and stays Send.
    let inspections: Vec<_> = ordered
        .map(|authority| (authority.clone(), RetirementIntent::Inactive))
        .chain(
            hints
                .into_iter()
                .take(RETRIES_PER_PASS)
                .map(|authority| (authority, RetirementIntent::Cooperative)),
        )
        .collect();
    stream::iter(inspections)
        .map(|(authority, intent)| inspect_retirement(port, authority, intent))
        .buffer_unordered(RETRIES_PER_PASS)
        .collect::<()>()
        .await;
}

// formal: core — Service the cancelled receivers that are due concurrently with live receiver custody and acquisition polling. | agent_ownership::coordinator_rules::cleanup_is_due
pub async fn service_retirements<Port: ContainmentRetirementPort>(
    port: &Port,
    coordinator: &OwnershipCoordinator,
    cursor: &AtomicUsize,
    hints: Vec<Arc<Authority>>,
) -> Result<(), OwnershipError> {
    let owned = coordinator.owned().await;
    port.retain_timings(&owned);
    let pending = coordinator.cancelled_receivers().await;
    let cleanup = stream::iter(pending)
        .map(|authority| settle_cancelled(port, coordinator, authority))
        .buffer_unordered(RETRIES_PER_PASS)
        .collect::<()>();
    let discovery = discover_retirements(port, &owned, cursor, hints);
    let (_, _, acquisitions) =
        tokio::join!(cleanup, discovery, coordinator.poll_acquisitions());
    acquisitions
}

#[cfg(test)]
#[allow(dead_code)]
fn service_retirements_is_send<Port: ContainmentRetirementPort>(
    port: &Port,
    coordinator: &OwnershipCoordinator,
    cursor: &AtomicUsize,
) {
    fn send<T: Send>(_: T) {}
    send(service_retirements(port, coordinator, cursor, Vec::new()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_ownership::PROTOCOL_VERSION;

    #[tokio::test(start_paused = true)]
    async fn intent_timers_clear_independently_and_admit_at_the_exact_grace() {
        let authority = Authority::new(
            OwnershipToken {
                agent_id: AgentId("agent".into()),
                instance_id: "manager".into(),
                epoch: 1,
                protocol: PROTOCOL_VERSION,
            },
            Instant::now() + Duration::from_secs(240),
        );
        let mut times = IntentTimes::default();
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true, Instant::now));
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(!times.eligible(
            &authority,
            RetirementIntent::Cooperative,
            true,
            Instant::now
        ));

        tokio::time::advance(Duration::from_secs(30) - Duration::from_nanos(1)).await;
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true, Instant::now));
        tokio::time::advance(Duration::from_nanos(1)).await;
        assert!(times.eligible(&authority, RetirementIntent::Inactive, true, Instant::now));
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, false, Instant::now));
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true, Instant::now));

        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(times.eligible(
            &authority,
            RetirementIntent::Cooperative,
            true,
            Instant::now
        ));
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true, Instant::now));

        let inactive = times.entries[&authority.token.agent_id].inactive;
        assert!(inactive.is_some());
        authority.revoke();
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, false, Instant::now));
        assert_eq!(times.entries[&authority.token.agent_id].inactive, inactive);
    }

    #[tokio::test(start_paused = true)]
    async fn an_earlier_clock_starts_only_its_own_timer_and_never_moves_a_running_one() {
        let until = Instant::now() + Duration::from_secs(120);
        let token = OwnershipToken {
            agent_id: AgentId("agent".into()),
            instance_id: "manager".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        };
        let mut successor = token.clone();
        successor.epoch += 1;
        let old = Authority::new(token, until);
        let next = Authority::new(successor, until);
        let mut times = IntentTimes::default();
        let inactive = RetirementIntent::Inactive;
        let minute_ago: fn() -> Instant = || Instant::now() - Duration::from_secs(60);
        let began = minute_ago();

        assert!(!times.eligible(&old, inactive, true, minute_ago));
        assert!(times.eligible(&old, inactive, true, Instant::now));
        assert!(!times.eligible(&old, RetirementIntent::Cooperative, true, Instant::now));

        // A stale owner keeps its timer and is never eligible.
        old.revoke();
        for observed in [false, true] {
            assert!(!times.eligible(&old, inactive, observed, Instant::now));
        }
        assert_eq!(times.entries[&old.token.agent_id].inactive, Some(began));

        // A new owner starts afresh. A clock behind its start counts as no time.
        assert!(!times.eligible(&next, inactive, true, Instant::now));
        assert!(!times.eligible(&next, inactive, true, minute_ago));
        assert_eq!(times.timed_owner(&next.token.agent_id), Some(&next.token));
    }

    #[tokio::test(start_paused = true)]
    async fn prune_stale_timers_without_resetting_confirmed_owners() {
        let now = Instant::now();
        let expires = now + Duration::from_secs(240);
        let owned = Authority::new(
            OwnershipToken {
                agent_id: AgentId("retained".into()),
                instance_id: "manager".into(),
                epoch: 1,
                protocol: PROTOCOL_VERSION,
            },
            expires,
        );
        let stale = Authority::new(
            OwnershipToken {
                agent_id: AgentId("stale".into()),
                ..owned.token.clone()
            },
            expires,
        );
        let replacement = Authority::new(
            OwnershipToken {
                epoch: 2,
                ..stale.token.clone()
            },
            expires,
        );

        let mut times = IntentTimes::default();
        for authority in [&owned, &stale] {
            for intent in [RetirementIntent::Inactive, RetirementIntent::Cooperative] {
                assert!(!times.eligible(authority, intent, true, Instant::now));
            }
        }
        tokio::time::advance(Duration::from_secs(60)).await;
        times.retain(&[replacement, owned.clone()]);

        assert_eq!(times.timed_owner(&stale.token.agent_id), None);
        let retained = &times.entries[&owned.token.agent_id];
        assert_eq!(retained.token, owned.token);
        assert_eq!(retained.inactive, Some(now));
        assert_eq!(retained.cooperative, Some(now));
        assert!(times.eligible(&owned, RetirementIntent::Inactive, true, Instant::now));
        assert!(times.eligible(&owned, RetirementIntent::Cooperative, true, Instant::now));
        times.retain(&[]);
        assert_eq!(times.timed_owner(&owned.token.agent_id), None);
    }

    #[tokio::test(start_paused = true)]
    async fn late_completion_cannot_clear_successor_intent_timing() {
        let old = Authority::new(
            OwnershipToken {
                agent_id: AgentId("agent".into()),
                instance_id: "manager".into(),
                epoch: 1,
                protocol: PROTOCOL_VERSION,
            },
            Instant::now() + Duration::from_secs(120),
        );
        let mut token = old.token.clone();
        token.epoch += 1;
        let next = Authority::new(token, Instant::now() + Duration::from_secs(120));
        let mut times = IntentTimes::default();
        assert!(!times.eligible(&old, RetirementIntent::Inactive, true, Instant::now));
        tokio::time::advance(Duration::from_secs(50)).await;
        assert!(!times.eligible(&next, RetirementIntent::Inactive, true, Instant::now));
        times.remove(&old.token);
        assert_eq!(times.timed_owner(&next.token.agent_id), Some(&next.token));
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(times.eligible(&next, RetirementIntent::Inactive, true, Instant::now));
        times.remove(&next.token);
        assert!(times.entries.is_empty());
        assert_eq!(times.timed_owner(&next.token.agent_id), None);
    }
}
