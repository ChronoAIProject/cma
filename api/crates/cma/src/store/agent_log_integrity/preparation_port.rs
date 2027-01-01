//! MongoDB and startup diagnostics for bounded Agent log preparation.
use super::*;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_conversation_service::agent_log_preparation::{self, prepare_cohort};
use cma_conversation_service::cohort_preparation_rules::{
    cohort_cas_result, cohort_checkpoint_result, cohort_commit_result, PreparationError,
};
#[cfg(test)]
use std::time::Duration;
use tokio::time::Instant;

#[cfg(test)]
#[path = "preparation/tests.rs"]
mod tests;

impl MongoSandboxStore {
    // formal: core — Run the Service cohort scheduler with the existing Store preparation and admission effects. | cma_conversation_service::agent_log_preparation::prepare_cohort
    pub(crate) async fn prepare_bounded_admission(self, ids: &[AgentId]) -> Result<Self, String> {
        // No tasks are detached and no user request performs cohort preparation.
        // A timed-out session is dropped/aborted by the driver. An ambiguous
        // metadata-only commit can be verified safely on the next startup.
        prepare_cohort(self, ids, Instant::now, async |store, id| {
            let result = prepare(store, id).await;
            admit_prepared_agent(&mut store.bounded_admission_agents, id, result)
        })
        .await
    }
}

// formal: core — Apply the Service admission action and report the original missing-member event. | cma_conversation_service::agent_log_preparation::admit_prepared_agent
fn admit_prepared_agent(
    admitted: &mut std::collections::BTreeSet<AgentId>,
    id: &AgentId,
    result: Result<(), PreparationError>,
) -> Result<(), String> {
    agent_log_preparation::admit_prepared_agent(admitted, id, result, record_missing_agent)
}

// formal: no decision — Forward the original diagnostic with only the hashed Agent ID.
fn record_missing_agent(id: &AgentId) {
    tracing::warn!(
        target: "cma_startup",
        parent: None,
        phase = "agent_log_admission",
        outcome = "skipped",
        reason = "agent_missing",
        agent_hash = %format_args!("{:x}", Sha256::digest(id.as_str())),
        "Skipped a missing Agent during log admission preparation"
    );
}

// formal: core — Project the MongoDB observations and hand off the checkpoint, exact matched count and commit disposition. First driver failure ends the attempt. | cma_conversation_service::cohort_preparation_rules::cohort_checkpoint_result | cma_conversation_service::cohort_preparation_rules::cohort_cas_result | cma_conversation_service::cohort_preparation_rules::cohort_commit_result
pub(super) async fn prepare(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<(), PreparationError> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| "preparation session unavailable")?;
    start_transaction(&mut session)
        .await
        .map_err(|_| "preparation transaction unavailable")?;
    let Some(row) = store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut session)
        .await
        .map_err(|_| "preparation lookup unavailable")?
    else {
        session
            .abort_guarded()
            .await
            .map_err(|_| "preparation abort unavailable")?;
        return Err(PreparationError::AgentMissing);
    };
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
    let observed = audit_checkpoint(store, &agent, &entries, &mut session)
        .await
        .map(|checkpoint| {
            let valid = checkpoint.valid;
            (checkpoint, valid)
        });
    let semantic = match cohort_checkpoint_result(observed) {
        Ok(semantic) => semantic,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(error);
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
    if let Err(error) = cohort_cas_result(result.matched_count) {
        let _ = session.abort_guarded().await;
        return Err(error);
    }
    let outcome = commit_transaction(&mut session).await;
    cohort_commit_result(matches!(outcome, CommitOutcome::Committed))
}
