//! Exact head evidence for recovery that only fences an unchanged terminal Agent.
use super::{legacy_after_head_filter, QUARANTINE_FIELD};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_storage::legacy_proof::point_read;
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_segments::TransactionLogError,
};
use layer2_core::{ids::AgentId, sandbox::store::SandboxStoreError};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

#[doc(hidden)]
#[path = "recovery_rules.rs"]
pub mod rules;

// formal: core — Confirm the original terminal log head on one caller session. | BSON and MongoDB driver | Run the admitted reads in order and preserve driver and codec refusals through recovery_tail_read. | agent_log_storage::recovery::rules::successor_bound
pub async fn exact_recovery_head<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &AgentId,
    head: u64,
    row: &Document,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    use rules::{recovery_tail_read, FirstRead, Tail};

    let bound = match rules::first_read(head, row.contains_key(QUARANTINE_FIELD)) {
        FirstRead::Refuse => return Ok(false),
        FirstRead::LookForSuccessor => None,
        FirstRead::ReadTail(sequence) => {
            let point = doc! { "_id": log_id(agent, sequence) };
            let decoded = point_read(store, point, false, session, false)
                .await?
                .map(|raw| {
                    let document = Document::try_from(&raw)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    let entry = read_entry(&document)?;
                    Ok::<_, SandboxStoreError>((document, entry))
                });
            let Some((document, entry)) = recovery_tail_read(decoded)? else {
                return Ok(false);
            };
            let tail = Tail {
                agent: entry.agent_id.as_str(),
                sequence: entry.seq,
                quarantined: document.contains_key(QUARANTINE_FIELD),
            };
            let Some(bound) = rules::successor_bound(agent.as_str(), sequence, tail) else {
                return Ok(false);
            };
            Some(bound)
        }
    };
    let filter = legacy_after_head_filter(agent.as_str(), bound);
    let successor = point_read(store, filter, true, session, false).await?;
    Ok(rules::confirms_head(successor.as_ref()))
}
