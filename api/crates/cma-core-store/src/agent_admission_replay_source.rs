//! Scan the retained admission source without changing the caller's session or read-only policy.

use crate::agent_log_segments::TransactionLogError;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::ClientSession;
use std::future::Future;

pub mod rules;
use rules::{replay_source_plan, retain_first};
pub use rules::{ReplayRead, ReplaySourcePlan};

pub trait ReplaySourcePort: Sync {
    fn scan_source(
        &self,
        plan: ReplaySourcePlan,
        agent: &AgentId,
        through: u64,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
    ) -> impl Future<Output = Result<(), TransactionLogError>> + Send;
}

// formal: core — Retain the first event from the exact requested admission replay scan. | MongoDB source stream and existing integrity scanner | Apply the exact read-mode plan before scanning and use retain_first to keep the first visited row. | agent_admission_replay_source::rules::replay_source_plan
pub async fn legacy_initial(
    store: &impl ReplaySourcePort,
    agent: &Agent,
    session: &mut ClientSession,
    read: ReplayRead,
) -> Result<Option<AgentLogEntry>, TransactionLogError> {
    let last_seq = agent.conversation.last_seq;
    let mut initial_log = None;
    store
        .scan_source(
            replay_source_plan(read),
            &agent.id,
            last_seq,
            session,
            |entry| {
                initial_log = retain_first(initial_log.take(), entry);
                Ok(())
            },
        )
        .await?;
    Ok(initial_log)
}
