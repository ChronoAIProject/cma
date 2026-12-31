//! Agents whose unclear send should be checked before the next interval.

use std::{collections::BTreeSet, sync::Mutex};

use layer2_core::AgentId;
use tokio::sync::Notify;

const CAPACITY: usize = 256;

/// A lost entry only delays the check until the next interval.
#[derive(Default)]
pub(in crate::sandbox) struct UnclearSends {
    agents: Mutex<BTreeSet<AgentId>>,
    reported: Notify,
}

impl UnclearSends {
    // formal: no decision — Keep a bounded hint. The durable records decide the check.
    pub(super) fn report(&self, agent: &AgentId) {
        let mut agents = self
            .agents
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if agents.len() < CAPACITY {
            agents.insert(agent.clone());
        }
        drop(agents);
        self.reported.notify_one();
    }

    /// Wait for at least one report and take all of them.
    // formal: no decision — Hand over the collected hints.
    pub(in crate::sandbox) async fn take(&self) -> Vec<AgentId> {
        loop {
            let agents = std::mem::take(
                &mut *self
                    .agents
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            );
            if !agents.is_empty() {
                return agents.into_iter().collect();
            }
            self.reported.notified().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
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
        assert_eq!(sends.take().await, vec![agent]);
    }
}
