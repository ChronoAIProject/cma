//! Wake scoped reconciliation when a queued Message's retained hold ends.
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::AgentId;
use tokio::task::{Id, JoinHandle};
use tokio::time::{sleep_until, Instant};

use super::{
    wake_rule::{connection_retry_wake, retained_wake_completion, ConnectionRetryWake, RetainedWakeCompletion},
    OnDemandAttachments,
};
use crate::store::MongoSandboxStore;

pub(super) struct RetainedWake {
    until: u64,
    task: JoinHandle<()>,
}

impl Drop for RetainedWake {
    // formal: blocked — Tokio cancels the task created by schedule_retained_retry from the checked wake rule. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl OnDemandAttachments {
    // formal: blocked — Read the MongoDB ledger and wall clock, then arm the Tokio timer selected by wake_rule::connection_retry_wake under the pending-wake lock. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn schedule_retained_retry(
        self: &Arc<Self>,
        store: &MongoSandboxStore,
        agent_id: &AgentId,
        observed_at: SystemTime,
        until: u64,
    ) {
        let waiting = store
            .waiting_message_for_connection_retry(agent_id)
            .await
            .unwrap_or(false);
        let mut pending = self
            .retained_wakes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
        let monotonic_now = Instant::now();
        let armed = pending.get(agent_id).map(|wake| wake.until);
        let observed_at = observed_at
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let until = match connection_retry_wake(
            waiting,
            observed_at.as_secs(),
            now.as_secs(),
            until,
            armed,
        ) {
            ConnectionRetryWake::None => return,
            ConnectionRetryWake::Request(consume_same_deadline) => {
                if consume_same_deadline {
                    pending.remove(agent_id);
                }
                self.request(agent_id);
                return;
            }
            ConnectionRetryWake::Arm(until) => until,
        };
        let delay = Duration::from_secs(until).saturating_sub(now);
        let Some(deadline) = monotonic_now.checked_add(delay) else {
            return;
        };
        let demand = Arc::downgrade(self);
        let store = store.clone();
        let agent_id = agent_id.clone();
        let task_agent = agent_id.clone();
        let task = tokio::spawn(async move {
            sleep_until(deadline).await;
            let waiting = store
                .waiting_message_for_connection_retry(&task_agent)
                .await
                .unwrap_or(false);
            if let Some(demand) = demand.upgrade() {
                demand.finish_retained_wake(&task_agent, tokio::task::id(), waiting);
            }
        });
        pending.insert(agent_id, RetainedWake { until, task });
    }

    // formal: no decision — Use the exact Tokio task identity and ledger demand with sandbox::live_agents::recovery::wake_rule::retained_wake_completion before touching the locked slot.
    fn finish_retained_wake(&self, agent_id: &AgentId, timer: Id, waiting: bool) {
        let mut pending = self
            .retained_wakes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let armed = pending.get(agent_id).map(|wake| wake.task.id());
        match retained_wake_completion(armed, timer, waiting, |current, elapsed| current == elapsed) {
            RetainedWakeCompletion::KeepPending => {}
            RetainedWakeCompletion::Consume => {
                pending.remove(agent_id);
            }
            RetainedWakeCompletion::ConsumeAndRequest => {
                pending.remove(agent_id);
                self.request(agent_id);
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn assert_elapsed_retry_wake_is_replaced(
        self: &Arc<Self>,
        store: &MongoSandboxStore,
        agent_id: &AgentId,
    ) {
        // The old task has sampled no demand and has not yet finished under
        // the lock. Its deadline is already past when a new message is seen.
        let observed_at = SystemTime::now();
        let old_until = observed_at
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 1;
        let old = RetainedWake {
            until: old_until,
            task: tokio::spawn(std::future::pending()),
        };
        let old_task = old.task.id();
        assert!(self
            .retained_wakes
            .lock()
            .unwrap()
            .insert(agent_id.clone(), old)
            .is_none());

        let new_until = old_until + 60;
        self.schedule_retained_retry(store, agent_id, observed_at, new_until)
            .await;
        let replacement = {
            let pending = self.retained_wakes.lock().unwrap();
            let wake = pending
                .get(agent_id)
                .expect("positive demand can replace an elapsed timer");
            assert_eq!(wake.until, new_until);
            assert_ne!(wake.task.id(), old_task);
            wake.task.id()
        };

        self.finish_retained_wake(agent_id, old_task, false);
        assert_eq!(
            self.retained_wakes
                .lock()
                .unwrap()
                .get(agent_id)
                .map(|wake| wake.task.id()),
            Some(replacement)
        );
        self.clear(agent_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_original_elapsed_timer_consumes_or_wakes() {
        let demand = OnDemandAttachments::new(Arc::default());
        let agent_id = AgentId::generate();
        let foreign = tokio::spawn(std::future::pending::<()>());
        demand.finish_retained_wake(&agent_id, foreign.id(), true);
        assert!(!demand.is_requested(&agent_id));

        let task = tokio::spawn(std::future::pending::<()>());
        let current = task.id();
        demand.retained_wakes.lock().unwrap().insert(
            agent_id.clone(),
            RetainedWake { until: 17, task },
        );
        demand.finish_retained_wake(&agent_id, foreign.id(), true);
        assert_eq!(
            demand.retained_wakes.lock().unwrap().get(&agent_id).unwrap().task.id(),
            current,
        );
        assert!(!demand.is_requested(&agent_id));
        demand.finish_retained_wake(&agent_id, current, false);
        assert!(!demand.retained_wakes.lock().unwrap().contains_key(&agent_id));
        assert!(!demand.is_requested(&agent_id));

        let task = tokio::spawn(std::future::pending::<()>());
        let current = task.id();
        demand.retained_wakes.lock().unwrap().insert(
            agent_id.clone(),
            RetainedWake { until: 19, task },
        );
        demand.finish_retained_wake(&agent_id, current, true);
        assert!(!demand.retained_wakes.lock().unwrap().contains_key(&agent_id));
        assert!(demand.is_requested(&agent_id));
        foreign.abort();
    }
}
