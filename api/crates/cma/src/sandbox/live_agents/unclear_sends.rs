//! Agents whose unclear send should be checked before the next interval.

use std::{
    collections::BTreeSet,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use layer2_core::AgentId;
use tokio::sync::Notify;

const CAPACITY: usize = 256;
/// The check compares whole seconds of the database clock. One second lets that
/// clock pass a send that just ended, and joins reports that come together.
const COLLECT: Duration = Duration::from_secs(1);

/// A lost entry only delays the check until the next interval.
#[derive(Default)]
pub(in crate::sandbox) struct UnclearSends {
    agents: Mutex<BTreeSet<AgentId>>,
    reported: Notify,
}

impl UnclearSends {
    // formal: no decision — Keep a bounded hint. The durable records decide the check.
    pub(super) fn report(&self, agent: &AgentId) {
        let mut agents = self.agents();
        if agents.len() < CAPACITY {
            agents.insert(agent.clone());
        }
        drop(agents);
        self.reported.notify_one();
    }

    /// Wait for at least one report and take all that came within a second.
    /// A dropped wait leaves the reports for the next one.
    // formal: no decision — Hand over the collected hints.
    pub(in crate::sandbox) async fn take(&self) -> Vec<AgentId> {
        while self.agents().is_empty() {
            self.reported.notified().await;
        }
        tokio::time::sleep(COLLECT).await;
        std::mem::take(&mut *self.agents()).into_iter().collect()
    }

    // formal: no decision — A panic elsewhere cannot make a hint unusable.
    fn agents(&self) -> MutexGuard<'_, BTreeSet<AgentId>> {
        self.agents
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn one_report_wakes_one_later_check() {
        let sends = UnclearSends::default();
        let agent = AgentId("agt_unclear".into());
        sends.report(&agent);
        sends.report(&agent);
        assert_eq!(sends.take().await, vec![agent.clone()]);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), sends.take())
                .await
                .is_err()
        );
        sends.report(&agent);
        // A wait that ends before the second is over loses no report.
        assert!(tokio::time::timeout(COLLECT / 2, sends.take())
            .await
            .is_err());
        let other = AgentId("agt_unclear_too".into());
        sends.report(&other);
        assert_eq!(sends.take().await, vec![agent, other]);
    }
}
