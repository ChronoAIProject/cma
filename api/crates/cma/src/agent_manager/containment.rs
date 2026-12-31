use super::maintenance::inactive_receiver;
use cma_operation_runner::receiver_maintenance::cooperative_handoff_blocked;
use super::*;
use cma_operation_runner::receiver::{
    cooperative_retirement_eligible, displaced_lease_owned_by, retirement_grace_elapsed,
    retirement_timer_action, PresentReceiver, RetirementTimerAction,
};
use futures_util::{stream, StreamExt};
use layer2_core::{
    agent_ownership::{Authority, OwnershipError, OwnershipToken, RetirementIntent},
    sandbox::{store::AgentWorkerStore as _, Agent},
    AgentId,
};
use std::collections::BTreeMap;

#[cfg(test)]
mod mongo_tests;

#[derive(Default)]
pub(super) struct IntentTimes {
    entries: BTreeMap<AgentId, Timers>,
}

struct Timers {
    token: OwnershipToken,
    cooperative: Option<Instant>,
    inactive: Option<Instant>,
}

impl IntentTimes {
    // formal: blocked — Read the runtime authority and carry the timer action through the token map and Tokio clock. | intent_timers_clear_independently_and_admit_at_the_exact_grace
    pub(super) fn eligible(
        &mut self,
        authority: &Authority,
        intent: RetirementIntent,
        observed: bool,
    ) -> bool {
        match retirement_timer_action(authority.is_current(), observed) {
            RetirementTimerAction::Preserve => false,
            RetirementTimerAction::Clear => {
                *self.timer(&authority.token, intent) = None;
                false
            }
            RetirementTimerAction::Measure => {
                let timer = self.timer(&authority.token, intent);
                retirement_grace_elapsed(timer.get_or_insert_with(Instant::now).elapsed().as_secs())
            }
        }
    }

    fn timer(&mut self, token: &OwnershipToken, intent: RetirementIntent) -> &mut Option<Instant> {
        let timers = self
            .entries
            .entry(token.agent_id.clone())
            .or_insert_with(|| Timers::new(token));
        if timers.token != *token {
            *timers = Timers::new(token);
        }
        match intent {
            RetirementIntent::Cooperative => &mut timers.cooperative,
            RetirementIntent::Inactive => &mut timers.inactive,
        }
    }

    pub(super) fn remove(&mut self, token: &OwnershipToken) {
        if self
            .entries
            .get(&token.agent_id)
            .is_some_and(|entry| entry.token == *token)
        {
            self.entries.remove(&token.agent_id);
        }
    }

    pub(super) fn retain(&mut self, owned: &[Arc<Authority>]) {
        self.entries
            .retain(|_, entry| owned.iter().any(|authority| authority.token == entry.token));
    }

    #[cfg(test)]
    pub(super) fn seed_elapsed(&mut self, token: &OwnershipToken, intent: RetirementIntent) {
        *self.timer(token, intent) = Some(Instant::now() - Duration::from_secs(61));
    }
}

impl Timers {
    fn new(token: &OwnershipToken) -> Self {
        Self {
            token: token.clone(),
            cooperative: None,
            inactive: None,
        }
    }
}

impl AgentManager {
    // formal: blocked — Read the intent map and runtime authority, then apply the runner's retirement decision. | cooperative_retirement_uses_current_authority_or_elapsed_absence
    pub(super) fn cooperative_retirement_eligible(
        &self,
        authority: &Authority,
        agent: Option<&Agent>,
    ) -> bool {
        let missing_elapsed = self.containment_times.lock().unwrap().eligible(
            authority,
            RetirementIntent::Cooperative,
            agent.is_none(),
        );
        let present = agent.map(|agent| {
            let current = authority.is_current();
            PresentReceiver {
                current,
                work_blocked: current
                    && cooperative_handoff_blocked(
                        authority.active_work_count(),
                        agent.conversation.active_turn,
                    ),
            }
        });
        cooperative_retirement_eligible(missing_elapsed, present)
    }

    // formal: blocked — Read the legacy lease and submit its MongoDB release only after the runner confirms the owner. | receiver::displaced_lease_owned_by
    pub(super) async fn release_displaced_lease(
        &self,
        authority: &Authority,
        agent: Option<&Agent>,
    ) {
        let (Some(store), Some(lease)) = (
            self.mongo_store.as_ref(),
            agent.and_then(|agent| agent.operation_lease()),
        ) else {
            return;
        };
        if !displaced_lease_owned_by(&lease.owner_member, &authority.token.instance_id) {
            return;
        }
        if let Err(error) = store
            .release_displaced_agent_operation_lease(&authority.token.agent_id, lease)
            .await
        {
            tracing::warn!(
                agent_id = %authority.token.agent_id,
                op_id = %lease.op_id,
                error = %error,
                "Failed to release displaced Agent operation lease during cooperative handoff"
            );
        }
    }

    pub(super) async fn service_retirements(
        &self,
        hints: Vec<Arc<Authority>>,
    ) -> Result<(), OwnershipError> {
        let owned = self.coordinator.owned().await;
        self.containment_times.lock().unwrap().retain(&owned);
        let pending = self.coordinator.cancelled_receivers().await;
        let cleanup = stream::iter(pending)
            .map(|authority| async move {
                self.registry.detach_owner(&authority.token);
                match self.coordinator.retirement_background(&authority).await {
                    Ok(Some(_)) => self
                        .containment_times
                        .lock()
                        .unwrap()
                        .remove(&authority.token),
                    Ok(None) => {}
                    Err(error) => authority.log_retirement_pending(&error),
                }
            })
            .buffer_unordered(4)
            .collect::<()>();
        let discovery = async {
            let count = owned.len();
            let start = self.retired_cursor.fetch_add(4, Ordering::Relaxed) % count.max(1);
            let inspections = (0..count.min(4))
                .map(|index| {
                    (
                        owned[(start + index) % count].clone(),
                        RetirementIntent::Inactive,
                    )
                })
                .chain(
                    hints
                        .into_iter()
                        .take(4)
                        .map(|authority| (authority, RetirementIntent::Cooperative)),
                );
            stream::iter(inspections)
                .map(|(authority, intent)| async move {
                    if !authority.is_current() {
                        return;
                    }
                    let observed = tokio::time::timeout(
                        Duration::from_secs(2),
                        self.store.get_agent(&authority.token.agent_id),
                    )
                    .await;
                    let Ok(Ok(agent)) = observed else {
                        return;
                    };
                    let eligible = match intent {
                        RetirementIntent::Inactive => {
                            let inactive = agent.as_ref().is_none_or(inactive_receiver);
                            self.containment_times
                                .lock()
                                .unwrap()
                                .eligible(&authority, intent, inactive)
                        }
                        RetirementIntent::Cooperative => {
                            self.cooperative_retirement_eligible(&authority, agent.as_ref())
                        }
                    };
                    if eligible {
                        if matches!(intent, RetirementIntent::Cooperative) {
                            self.release_displaced_lease(&authority, agent.as_ref())
                                .await;
                        }
                        match authority.begin_retirement(intent) {
                            Ok(()) => self.registry.detach_owner(&authority.token),
                            Err(error) => authority.log_retirement_pending(&error),
                        };
                    }
                })
                .buffer_unordered(4)
                .collect::<()>()
                .await;
        };
        let (_, _, acquisitions) =
            tokio::join!(cleanup, discovery, self.coordinator.poll_acquisitions());
        acquisitions?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true));
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(!times.eligible(&authority, RetirementIntent::Cooperative, true));

        tokio::time::advance(Duration::from_secs(30) - Duration::from_nanos(1)).await;
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true));
        tokio::time::advance(Duration::from_nanos(1)).await;
        assert!(times.eligible(&authority, RetirementIntent::Inactive, true));
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, false));
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true));

        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(times.eligible(&authority, RetirementIntent::Cooperative, true));
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, true));

        let inactive = times.entries[&authority.token.agent_id].inactive;
        assert!(inactive.is_some());
        authority.revoke();
        assert!(!times.eligible(&authority, RetirementIntent::Inactive, false));
        assert_eq!(times.entries[&authority.token.agent_id].inactive, inactive);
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
        assert!(!times.eligible(&old, RetirementIntent::Inactive, true));
        tokio::time::advance(Duration::from_secs(50)).await;
        assert!(!times.eligible(&next, RetirementIntent::Inactive, true));
        times.remove(&old.token);
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(times.eligible(&next, RetirementIntent::Inactive, true));
        times.remove(&next.token);
        assert!(times.entries.is_empty());
    }
}
