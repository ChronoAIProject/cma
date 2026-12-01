//! Validate the indexed log tip without loading its event payload.
use super::*;
use crate::store::sandbox_mongo::require_version;

pub(super) async fn require_tip(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let tip = store
        .agent_log
        .find_one(doc! { "agent_id": agent.id.as_str() })
        .hint(Hint::Name("agent_log_sequence".into()))
        .sort(doc! { "seq": -1 })
        .projection(doc! { "_id": 0, "seq": 1, "document_schema_version": version_projection() })
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    validate(tip.as_ref(), agent.conversation.last_seq).map_err(Into::into)
}

pub(super) fn validate(tip: Option<&Document>, head: u64) -> Result<(), SandboxStoreError> {
    let tip = tip.ok_or_else(invalid)?;
    // The indexed tip can determine a proof result before the body is read.
    require_version(tip).map_err(|_| invalid())?;
    if sequence(tip) != Some(head) {
        return Err(invalid());
    }
    Ok(())
}
