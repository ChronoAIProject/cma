//! Full semantic audits must revoke a disproved, previously trusted checkpoint.
use super::{metadata::history_identity, parse_integrity};
use crate::agent_log_segments::TransactionLogError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

#[doc(hidden)]
#[path = "semantic_audit_rules.rs"]
pub mod rules;
use rules::{AuditRow, AuditStep, AuditedAgent, PriorCheckpoint};

pub trait SemanticAuditTerminal: Sync {
    fn abort<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, ()>;
    fn quarantine<'a>(
        &'a self,
        row: &'a Document,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>>;
}

// formal: core — Validate retention and invalidate only previously trusted evidence. | MongoDB driver, BSON and Layer 2 checkpoints | Read the row only for an invalid fold, supply the stored checkpoint and both Layer 2 verdicts, and abort before the write that quarantines the exact row. | agent_log_storage::semantic_audit::rules::audit_step
pub async fn audit_observed(
    agents: &Collection<Document>,
    terminal: &impl SemanticAuditTerminal,
    agent: &Agent,
    entries: &[AgentLogEntry],
    session: &mut ClientSession,
    observed: Option<&Document>,
) -> Result<AgentLogCheckpoint, TransactionLogError> {
    let checkpoint = AgentLogCheckpoint::from_entries(agent, entries)?;
    // The complete structural validator has already checked this snapshot.
    // Only an invalid semantic fold needs this additional indexed lookup.
    let fetched;
    let row = match rules::audit_row(checkpoint.valid, observed) {
        AuditRow::Unneeded => return Ok(checkpoint),
        AuditRow::Observed(row) => row,
        AuditRow::LookUp => {
            fetched = agents
                .find_one(doc! { "_id": agent.id.as_str() })
                .session(&mut *session)
                .await
                .map_err(TransactionLogError::Driver)?
                .ok_or(SandboxStoreError::NotFound)?;
            &fetched
        }
    };
    let stored = parse_integrity(row)?;
    let prior = stored.as_ref().map(|stored| PriorCheckpoint {
        position: (stored.bound_agent_revision, stored.head_seq),
        history: &stored.history_identity,
        valid: stored.semantic.valid,
        matches_agent: stored.semantic.matches_agent(agent),
    });
    let history = history_identity(agent);
    let current = AuditedAgent {
        position: (agent.revision, agent.conversation.last_seq),
        history: &history,
    };
    if let AuditStep::Validate = rules::audit_step(checkpoint.valid, prior, current, None) {
        let retained = AgentLogCheckpoint::validate_retained_semantics(agent, entries);
        let step = rules::audit_step(checkpoint.valid, prior, current, Some(retained.is_ok()));
        if let (AuditStep::Quarantine, Err(corruption)) = (step, retained) {
            terminal.abort(session).await;
            terminal.quarantine(row).await?;
            return Err(corruption.into());
        }
    }
    // Legacy incomplete/unsupported histories remain explicitly untrusted;
    // their existing structural append contract is preserved.
    Ok(checkpoint)
}
