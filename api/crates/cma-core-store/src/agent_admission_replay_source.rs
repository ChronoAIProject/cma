//! Scan the retained admission source without changing the caller's session or read-only policy.

use crate::{
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort, TransactionLogError},
    agent_log_storage::complete_scan::{complete, CompleteScanOptions},
};
use layer2_core::sandbox::{Agent, AgentLogEntry};
use mongodb::ClientSession;

pub mod rules;
pub use rules::ReplayRead;
use rules::{replay_scan, replay_source_plan, retain_first};

// formal: core — Retain the first event from the exact requested admission replay scan. | MongoDB source stream and existing integrity scanner | Scan as replay_source_plan and replay_scan say for this read, and use retain_first to keep the first visited row. | agent_admission_replay_source::rules::replay_source_plan
pub async fn legacy_initial<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
    read: ReplayRead,
) -> Result<Option<AgentLogEntry>, TransactionLogError> {
    let scan = replay_scan(replay_source_plan(read));
    let options = CompleteScanOptions {
        snapshot: scan.snapshot,
        failure_policy: scan.failure_policy,
    };
    let last_seq = agent.conversation.last_seq;
    let mut initial_log = None;
    complete(
        store,
        scan.caller,
        &agent.id,
        last_seq,
        session,
        options,
        |entry| {
            initial_log = retain_first(initial_log.take(), entry);
            Ok(())
        },
    )
    .await?;
    Ok(initial_log)
}
