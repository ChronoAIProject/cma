//! Derived activity is used only by the enclosing still-open transaction.

use std::collections::BTreeMap;

use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
    AgentId,
};

pub mod rules;
use rules::{activity_capture_agent, scoped_activity};

pub struct CapturedActivities {
    rows: BTreeMap<AgentId, (Agent, Option<AgentLogEntry>)>,
}

impl CapturedActivities {
    // formal: no decision — Project membership of the Agent key in the captured inventory.
    pub fn contains(&self, agent: &Agent) -> bool {
        self.rows.contains_key(&agent.id)
    }

    // formal: core — Capture only live Agents and retain the checkpoint returned by the caller's scope. | sandbox_storage::inactivity_activity::rules::activity_capture_agent
    pub async fn capture<S, E>(
        agents: Vec<Agent>,
        scope: &mut S,
        capture_segmented: impl AsyncFn(&Agent, &mut S) -> Result<Option<Option<AgentLogEntry>>, E>,
    ) -> Result<Self, E> {
        let mut rows = BTreeMap::new();
        for agent in agents {
            let live = agent.status.is_live();
            let Some(agent) = activity_capture_agent(live, agent) else {
                continue;
            };
            if let Some(newest) = capture_segmented(&agent, scope).await? {
                rows.insert(agent.id.clone(), (agent, newest));
            }
        }
        Ok(Self { rows })
    }

    // formal: core — Use the scoped evidence only for the identical Agent aggregate. | sandbox_storage::inactivity_activity::rules::scoped_activity
    pub fn latest(
        &self,
        agent: &Agent,
    ) -> Result<Option<Option<AgentLogEntry>>, SandboxStoreError> {
        let observed = self.rows.get(&agent.id);
        scoped_activity(observed, agent, |captured, actual| captured == actual)
            .map(|entry| entry.cloned())
            .map_err(|_| SandboxStoreError::Conflict)
    }
}
