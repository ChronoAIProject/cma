//! A fresh observed hierarchy must still be live at the atomic Ready publication.
use super::persistence::read_startup_witness;
use super::prepared_replay::{fenced_out, READY_WITNESS};
use super::*;
use crate::store::agent_log_segments::admission::first_message;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};

use cma_core_store::agent_worker_transaction::title_history::{self, TitleHistoryError};
use cma_core_store::guarded::GuardedWriteError;
use layer2_core::sandbox::store::PreparedAgentOpenContext;

pub(in crate::store) use cma_core_store::agent_log_segments::startup_failure::claim::StartupHierarchy;
pub(in crate::store) use cma_core_store::agent_log_segments::startup_failure::lineage::{
    same_startup_operation, startup_write_filter,
};
#[cfg(test)]
pub(super) use cma_core_store::agent_worker_transaction::startup_parents::parent_fence;
pub(in crate::store) use cma_core_store::agent_worker_transaction::startup_parents::same_startup_parents;

pub(in crate::store) async fn startup_hierarchy(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    let core = store.core();
    core.startup_hierarchy(agent, super::super::sandboxes::read_sandbox, session)
        .await
}

/// Load the hierarchy while allowing the failure writer to examine a foreign Workspace.
pub(in crate::store) async fn read_startup_hierarchy(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    let core = store.core();
    core.read_startup_hierarchy(agent, super::super::sandboxes::read_sandbox, session)
        .await
}

/// Serialize startup with Pausing, child removal, and cleanup admission in the
/// same transaction as the Agent fence transition.
pub(in crate::store) async fn pin_startup_hierarchy(
    store: &MongoSandboxStore,
    hierarchy: &StartupHierarchy,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    let core = store.core();
    core.pin_startup_hierarchy(hierarchy, session).await
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

fn title_error(error: TitleHistoryError) -> GuardedWriteError {
    match error {
        TitleHistoryError::Invalid(reason) => GuardedWriteError::Invalid(reason),
        TitleHistoryError::Driver(error) => error.into(),
    }
}

pub(super) async fn proof_revision(
    store: &MongoSandboxStore,
    current: &Agent,
    observed: &PreparedAgentOpenContext,
    session: &mut mongodb::ClientSession,
) -> Result<u64, ApplyError> {
    super::super::native_prepared::open_ready_proof_revision(
        store,
        current,
        &observed.sandbox,
        &observed.workspace,
        &observed.worktree,
        session,
    )
    .await
    .map_err(ApplyError::Domain)?
    .ok_or(ApplyError::PreparedIneligible)
}

pub(in crate::store) struct StartupSnapshot {
    pub row: Document,
    pub current: Agent,
    pub hierarchy: StartupHierarchy,
}

pub(in crate::store) enum StartupSource {
    Fresh(Box<StartupSnapshot>),
    Refused(StartupOutcome),
}

pub(in crate::store) async fn verify_startup_source(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    session: &mut mongodb::ClientSession,
) -> Result<StartupSource, GuardedWriteError> {
    if let Some(outcome) = fenced_out(store, claim, session).await? {
        return Ok(StartupSource::Refused(outcome));
    }
    let Some(row) = store
        .agents
        .find_one(doc! {"_id": claim.agent.id.as_str()})
        .session(&mut *session)
        .await?
    else {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    };
    let current = read_agent(&row).map_err(invalid)?;
    if row.contains_key(READY_WITNESS) {
        return read_startup_witness(store, claim, proof, &current, &row, session)
            .await
            .map(StartupSource::Refused);
    }
    let now_filter = doc! {
        "_id": claim.agent.id.as_str(),
        "revision": i64::try_from(current.revision).map_err(invalid)?,
        "status": "starting",
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
        "$expr": {"$and": [
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
        ]},
    };
    // Numbered operation custody permits renewals independently of Agent writes.
    if current.requested_stop_reason.is_some()
        || store
            .agents
            .find_one(now_filter)
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await?
            .is_none()
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let persisted: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease").map_err(invalid)?.clone(),
    )
    .map_err(invalid)?;
    if !same_startup_operation(&persisted, &claim.lease)
        || row.get("startup_receiver_epoch")
            != Some(&record_bson(&claim.receiver_epoch).map_err(invalid)?)
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let record_matches = crate::store::agent_log_segments::startup_failure::matches_startup_record(
        &row, &current, claim,
    )
    .map_err(invalid)?
        || Box::pin(title_history::matches(
            store,
            &row,
            &current,
            claim,
            crate::sandbox::validate_skill_selection,
            session,
        ))
        .await
        .map_err(title_error)?;
    if !record_matches {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let first = match first_message::command_witness(store, &row, &current, session).await {
        Ok(first) => first,
        Err(GuardedWriteError::Invalid(_)) => {
            return Ok(StartupSource::Refused(StartupOutcome::Unresolved));
        }
        Err(error) => return Err(error),
    };
    if !super::rebuild_parents::fence_startup_receiver(
        store,
        &current.id,
        &persisted.owner_member,
        claim.receiver_epoch,
        session,
    )
    .await?
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    let Some(hierarchy) = startup_hierarchy(store, &current, session).await? else {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    };
    if !same_startup_parents(&hierarchy, claim)
        || hierarchy.worktree != claim.worktree
        || !pin_startup_hierarchy(store, &hierarchy, session).await?
        || first.receipt != claim.first_command
        || (first.receipt.is_some() && !first.pending)
        || first.hold != claim.first_command_hold
    {
        return Ok(StartupSource::Refused(StartupOutcome::Superseded));
    }
    Ok(StartupSource::Fresh(Box::new(StartupSnapshot {
        row,
        current,
        hierarchy,
    })))
}
