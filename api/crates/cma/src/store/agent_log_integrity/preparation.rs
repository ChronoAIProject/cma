//! Serial, bounded preparation before an explicit cohort can use trusted reads.
use super::*;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

#[cfg(test)]
mod tests;

const COHORT_CAP: usize = 16;
const AGENT_BUDGET: Duration = Duration::from_secs(10);
const COHORT_BUDGET: Duration = Duration::from_secs(60);

impl MongoSandboxStore {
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

fn admit_prepared_agent(
    admitted: &mut std::collections::BTreeSet<AgentId>,
    id: &AgentId,
    result: Result<(), PreparationError>,
) -> Result<(), String> {
    match result {
        Ok(()) => {
            admitted.insert(id.clone());
        }
        Err(PreparationError::AgentMissing) => {
            admitted.remove(id);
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
        Err(PreparationError::Failed(message)) => return Err(message.into()),
    }
    Ok(())
}

async fn prepare_cohort<T>(
    mut state: T,
    ids: &[AgentId],
    now: impl Fn() -> Instant,
    mut prepare_agent: impl AsyncFnMut(&mut T, &AgentId) -> Result<(), String>,
) -> Result<T, String> {
    if ids.len() > COHORT_CAP {
        return Err("Agent log admission cohort exceeds preparation budget".into());
    }
    timeout_at(now() + COHORT_BUDGET, async {
        for id in ids {
            timeout_at(now() + AGENT_BUDGET, prepare_agent(&mut state, id))
                .await
                .map_err(|_| "Agent log preparation timed out")??;
        }
        Ok(state)
    })
    .await
    .map_err(|_| "Agent log cohort preparation exceeded 60 seconds")?
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PreparationError {
    AgentMissing,
    Failed(&'static str),
}

impl From<&'static str> for PreparationError {
    fn from(message: &'static str) -> Self {
        Self::Failed(message)
    }
}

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
    let semantic = match audit_checkpoint(store.logs(), &agent, &entries, &mut session).await {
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
        _ => Err("preparation commit unconfirmed; cohort remains disabled".into()),
    }
}
