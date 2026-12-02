//! Build durable proof from a complete, validated Agent log.
use super::*;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn prepare_bounded_admission(
        mut self,
        ids: &[AgentId],
    ) -> Result<Self, String> {
        for id in ids {
            prepare(&self, id).await?;
        }
        // Fault-injection tests control the proof explicitly and must reach
        // the operation under test before any opportunistic repair.
        self.test_log_mode = super::fleet::TestLogMode::PreparedFixture;
        Ok(self)
    }
}

pub(super) async fn prepare(store: &MongoSandboxStore, id: &AgentId) -> Result<(), String> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| "preparation session unavailable")?;
    start_transaction(&mut session)
        .await
        .map_err(|_| "preparation transaction unavailable")?;
    let row = store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut session)
        .await
        .map_err(|_| "preparation lookup unavailable")?
        .ok_or("preparation Agent missing")?;
    let agent = crate::store::agents::read_agent(&row).map_err(|_| "preparation Agent invalid")?;
    let mut entries = Vec::new();
    let result = scan_complete_log_with_session(
        ScanCaller::RecoveryProof,
        store,
        id,
        agent.conversation.last_seq,
        &mut session,
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await;
    let summary = result.map_err(|_| "preparation history validation failed")?;
    let semantic = match audit_checkpoint(store, &agent, &entries, &mut session).await {
        Ok(semantic) if semantic.valid => semantic,
        _ => {
            let _ = session.abort_guarded().await;
            return Err("preparation semantic checkpoint unavailable".into());
        }
    };
    let integrity = integrity_document(&agent, &summary, agent.revision, semantic)
        .map_err(|_| "preparation metadata invalid")?;
    let result = store
        .agents
        .update_one(
            doc! {
                "_id": id.as_str(), "revision": agent.revision as i64,
                "last_seq": agent.conversation.last_seq as i64,
                "record.conversation.last_seq": agent.conversation.last_seq as i64,
                QUARANTINE_FIELD: { "$exists": false },
            },
            doc! { "$set": { INTEGRITY_FIELD: integrity } },
        )
        .session(&mut session)
        .await
        .map_err(|_| "preparation CAS unavailable")?;
    if result.matched_count != 1 {
        let _ = session.abort_guarded().await;
        return Err("preparation conflicted with an Agent writer".into());
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        _ => Err("preparation commit unconfirmed".into()),
    }
}
