//! Exact head evidence for recovery that only fences an unchanged terminal Agent.
use super::{legacy_after_head_filter, QUARANTINE_FIELD};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_segments::TransactionLogError,
};
use futures_util::future::BoxFuture;
use layer2_core::ids::AgentId;
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

#[doc(hidden)]
#[path = "recovery_rules.rs"]
pub mod rules;

pub trait RecoveryLogRead: Sync {
    fn recovery_log_point<'a>(
        &'a self,
        filter: Document,
        id_only: bool,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<RawDocumentBuf>, TransactionLogError>>;
}

// formal: core — Confirm the original terminal log head on one caller session. | BSON and MongoDB driver | Run the admitted reads in order and preserve driver refusal. | agent_log_storage::recovery::rules::successor_bound
pub async fn exact_recovery_head(
    source: &impl RecoveryLogRead,
    agent: &AgentId,
    head: u64,
    row: &Document,
    session: &mut ClientSession,
) -> Result<bool, TransactionLogError> {
    use rules::{FirstRead, Tail};

    let bound = match rules::first_read(head, row.contains_key(QUARANTINE_FIELD)) {
        FirstRead::Refuse => return Ok(false),
        FirstRead::LookForSuccessor => None,
        FirstRead::ReadTail(sequence) => {
            let Some(raw) = source
                .recovery_log_point(doc! { "_id": log_id(agent, sequence) }, false, session)
                .await?
            else {
                return Ok(false);
            };
            let Ok(document) = Document::try_from(&raw) else {
                return Ok(false);
            };
            let Ok(entry) = read_entry(&document) else {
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
    let successor = source.recovery_log_point(filter, true, session).await?;
    Ok(rules::confirms_head(successor.as_ref()))
}
