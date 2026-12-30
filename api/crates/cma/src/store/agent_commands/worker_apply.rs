use cma_core_store::command_worker_claim::{
    check_parent,
    rules::{
        interrupt_claim, interrupt_writes, observed_claim, InterruptWrites, ObservedCommand,
        SelectedCommand,
    },
    select_ready,
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommand, CommandAuthorizationAudit, CommandClaim,
    CommandClaimRequest, CommandLane, CommandLedgerError, InterruptBindReject,
};
use layer2_core::{sandbox::Agent, AgentId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{InsertOneModel, UpdateOneModel};
use mongodb::ClientSession;

use super::super::agents::read_agent;
use super::super::sandbox_mongo::{signed, MongoSandboxStore};
use super::worker::Change;
use super::{lane_records, records, ApplyError};

pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    change: &Change,
    session: &mut ClientSession,
) -> Result<super::worker::TransactionResult, ApplyError> {
    if let Change::Reconcile(id) = change {
        let (command, outcome) = layer2_core::diagnostic_context::DiagnosticContext::current()
            .with_phase("command_reconcile")
            .scope(super::reconcile::apply_observed(store, id, session))
            .await?;
        return Ok((Some(command), Some(outcome)));
    }
    apply_mutation(store, change, session)
        .await
        .map(|command| (command, None))
}

async fn apply_mutation(
    store: &MongoSandboxStore,
    change: &Change,
    session: &mut ClientSession,
) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
    let (claim, now) = match change {
        Change::Reconcile(_) => unreachable!("reconciliation handled before mutations"),
        Change::Claim { request, observed } => {
            return claim_next(store, request, observed.as_ref(), session).await
        }
        Change::Renew { claim, now, .. }
        | Change::Release { claim, now }
        | Change::Reject { claim, now, .. } => (claim, now),
    };
    let (mut command, mut lane, _) = load_claim(store, claim, now, session).await?;
    let revision = command.revision;
    match change {
        Change::Renew { expires_at, .. } => {
            let previous = &command.work.lease.as_ref().unwrap().expires_at;
            if layer2_core::seconds_from_rfc3339(expires_at)
                < layer2_core::seconds_from_rfc3339(previous)
            {
                return Err(CommandLedgerError::Invalid.into());
            }
            command.work.lease.as_mut().unwrap().expires_at = expires_at.clone();
            lane.lease.as_mut().unwrap().expires_at = expires_at.clone();
        }
        Change::Release { .. } => {
            command.work.lease = None;
            lane.lease = None;
        }
        Change::Reject { code, .. } => {
            command.reject_before_dispatch(claim, *code, now.clone())?;
            lane.lease = None;
        }
        Change::Claim { .. } | Change::Reconcile(_) => unreachable!(),
    }
    command.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
    let agent = load_agent(store, &claim.agent_id, session).await?;
    if !fence_parent(store, agent.as_ref(), session).await? {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    write(store, &command, revision, &lane, session).await?;
    Ok(Some(command))
}

pub(super) async fn load_claim(
    store: &MongoSandboxStore,
    claim: &CommandClaim,
    now: &str,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
    let (lane, row) = lane_with(
        store,
        &claim.agent_id,
        store.agent_commands.name(),
        claim.command_id.as_str(),
        session,
    )
    .await?
    .ok_or_else(|| {
        InterruptBindReject::LaneClaim.record();
        CommandLedgerError::StaleClaim
    })?;
    lane.require_claim(claim, now)
        .inspect_err(|_| InterruptBindReject::LaneClaim.record())?;
    let row = row.ok_or_else(|| {
        InterruptBindReject::CommandClaim.record();
        CommandLedgerError::StaleClaim
    })?;
    let command = records::read(&row)?;
    command
        .require_claim(claim, now)
        .inspect_err(|_| InterruptBindReject::CommandClaim.record())?;
    if lane.lease != command.work.lease {
        return Err(CommandLedgerError::Corrupt.into());
    }
    Ok((command, lane, row))
}

// Unwind in the lookup so a large queue never becomes one BSON document.
async fn lane_rows(
    store: &MongoSandboxStore,
    agent: &AgentId,
    collection: &str,
    filter: Document,
    session: &mut ClientSession,
) -> Result<mongodb::SessionCursor<Document>, ApplyError> {
    Ok(store
        .agent_command_orders
        .aggregate([
            doc! { "$match": { "_id": agent.as_str() } },
            doc! { "$lookup": {
                "from": collection,
                "pipeline": [{ "$match": filter }],
                "as": "related",
            } },
            doc! { "$unwind": { "path": "$related", "preserveNullAndEmptyArrays": true } },
        ])
        .session(&mut *session)
        .await?)
}

// Keep the lane when the related record is missing so orphan handling and
// lane checks retain their order.
async fn lane_with(
    store: &MongoSandboxStore,
    agent: &AgentId,
    collection: &str,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<(CommandLane, Option<Document>)>, ApplyError> {
    let mut rows = lane_rows(store, agent, collection, doc! {"_id": id}, session).await?;
    let Some(mut row) = rows.next(&mut *session).await.transpose()? else {
        return Ok(None);
    };
    let lane = lane_records::read(&row, agent.as_str())?;
    let related = match row.remove("related") {
        Some(Bson::Document(row)) => Some(row),
        None => None,
        _ => return Err(CommandLedgerError::Corrupt.into()),
    };
    Ok(Some((lane, related)))
}

async fn claim_next(
    store: &MongoSandboxStore,
    request: &CommandClaimRequest,
    observed: Option<&(layer2_core::ids::AgentCommandId, u64)>,
    session: &mut ClientSession,
) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
    let Some((mut lane, agent)) = lane_with(
        store,
        &request.agent_id,
        store.agents.name(),
        request.agent_id.as_str(),
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    if lane
        .lease
        .as_ref()
        .is_some_and(|lease| lease.live_at(&request.now))
    {
        return Ok(None);
    }
    let agent = agent
        .as_ref()
        .map(read_agent)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let Some((mut command, _)) = select_next(
        store,
        &request.agent_id,
        agent.as_ref(),
        &request.now,
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    if !observed_claim(
        observed.map(|(id, revision)| ObservedCommand {
            id: id.as_str(),
            revision: *revision,
        }),
        SelectedCommand {
            id: command.receipt.envelope.command_id.as_str(),
            revision: command.revision,
        },
    ) {
        return Ok(None);
    }
    let revision = command.revision;
    if !lane.claim(&mut command, request)? {
        return Ok(None);
    }
    if !fence_parent(store, agent.as_ref(), session).await? {
        // An empty selection permits queued preparation in the worker.
        return Err(CommandLedgerError::StaleClaim.into());
    }
    write(store, &command, revision, &lane, session).await?;
    Ok(Some(command))
}

pub(super) async fn claim_interrupt(
    store: &MongoSandboxStore,
    agent: &Agent,
    proposed: &CommandClaim,
    observed: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
    let mut rows = lane_rows(
        store,
        &agent.id,
        store.agent_commands.name(),
        queued_commands(&agent.id),
        session,
    )
    .await?;
    let mut lane = None;
    let mut ordered = Vec::new();
    while let Some(row) = rows.next(&mut *session).await {
        let mut row = row?;
        if lane.is_none() {
            lane = Some(lane_records::read(&row, agent.id.as_str())?);
        }
        match row.remove("related") {
            Some(Bson::Document(command)) => ordered.push((records::read(&command)?, command)),
            None => return Err(CommandLedgerError::StaleClaim.into()),
            _ => return Err(CommandLedgerError::Corrupt.into()),
        }
    }
    let mut lane = lane.ok_or(CommandLedgerError::StaleClaim)?;
    let (mut command, row) = select_ready(ordered, Some(agent), &layer2_core::now_rfc3339())
        .ok_or(CommandLedgerError::StaleClaim)?;
    let request = CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: proposed.holder.clone(),
        now: layer2_core::now_rfc3339(),
        expires_at: observed.queue_deadline.clone(),
    };
    if !interrupt_claim(
        command == *observed,
        matches!(command.receipt.envelope.command, AgentCommand::Interrupt),
        command.queue_expired(&request.now),
    ) || !lane.claim(&mut command, &request)?
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    lane.require_claim(proposed, &request.now)?;
    Ok((command, lane, row))
}

fn queued_commands(id: &AgentId) -> Document {
    doc! { "agent_id": id.as_str(), "status": { "$in": ["queued", "waiting_action"] } }
}

async fn select_next(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    agent: Option<&Agent>,
    now: &str,
    session: &mut ClientSession,
) -> Result<Option<(AdmittedAgentCommand, Document)>, ApplyError> {
    let mut candidates = store
        .agent_commands
        .find(queued_commands(agent_id))
        .session(&mut *session)
        .await?;
    let mut ordered = Vec::new();
    while let Some(document) = candidates.next(&mut *session).await {
        let document = document?;
        ordered.push((records::read(&document)?, document));
    }
    Ok(select_ready(ordered, agent, now))
}

pub(super) async fn load_agent(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut ClientSession,
) -> Result<Option<Agent>, ApplyError> {
    store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .session(session)
        .await?
        .as_ref()
        .map(read_agent)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt.into())
}

// formal: core — Check a missing parent only if its guarded update did not match. | command_worker_claim::rules::parent_fence
pub(super) async fn fence_parent(
    store: &MongoSandboxStore,
    agent: Option<&Agent>,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    // An orphan command remains claimable for terminal refusal.
    let Some(agent) = agent else { return Ok(true) };
    check_parent(
        session,
        |session| async move {
            let matched = write_parent_fence(store, agent, &mut *session).await?;
            Ok((session, matched))
        },
        |session| async move {
            Ok(store
                .sandboxes
                .find_one(doc! { "_id": agent.sandbox_id.as_str() })
                .projection(doc! { "_id": 1 })
                .session(session)
                .await?
                .is_none())
        },
    )
    .await
}

pub(super) async fn write_parent_fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let updated = crate::store::work_lease_update::with_fence(
        &store.sandboxes,
        doc! {
            "_id": agent.sandbox_id.as_str(),
            "document_schema_version": crate::store::work_schema::versions(),
            "owner": agent.owner.as_str(),
            "record.owner": agent.owner.as_str(),
        },
        None,
        "agent_command_worker_fence",
        session,
    )
    .await?;
    Ok(updated.matched_count == 1)
}

/// The pending Stop has a dispatch, so it cannot release an unexecuted budget.
/// A matched-count failure must abort the whole transaction, including the audit.
// formal: core — Interpret the exact ordered MongoDB command, lane and audit results. | command_worker_claim::rules::interrupt_writes
pub(in crate::store) async fn write_interrupt(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
    lane: &CommandLane,
    audit: &CommandAuthorizationAudit,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let models = vec![
        command_update(store, command, expected_revision)?.into(),
        lane_update(store, command, lane)?.into(),
        InsertOneModel::builder()
            .namespace(store.command_authorization_audits.namespace())
            .document(super::audit::document(audit)?)
            .build()
            .into(),
    ];
    let Some(result) = super::reserve::try_ordered_writes(store, models, session).await? else {
        write(store, command, expected_revision, lane, session).await?;
        return super::audit::append(store, audit, session).await;
    };
    let matched = |index| {
        result
            .update_results
            .get(&index)
            .map(|row| row.matched_count)
    };
    match interrupt_writes(
        matched(0),
        matched(1),
        result.insert_results.contains_key(&2),
    ) {
        InterruptWrites::Conflict => Err(CommandLedgerError::Conflict.into()),
        InterruptWrites::MissingAudit => Err(CommandLedgerError::Corrupt.into()),
        InterruptWrites::Applied => Ok(()),
    }
}

fn lane_update(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    lane: &CommandLane,
) -> Result<UpdateOneModel, ApplyError> {
    Ok(UpdateOneModel::builder()
        .namespace(store.agent_command_orders.namespace())
        .filter(doc! { "_id": command.receipt.envelope.agent_id.as_str() })
        .update(doc! { "$set": lane_records::fields(lane)? })
        .build())
}

pub(in crate::store) async fn write(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
    lane: &CommandLane,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    write_command(store, command, expected_revision, session).await?;
    let model = lane_update(store, command, lane)?;
    let result = store
        .agent_command_orders
        .update_one(model.filter, model.update)
        .session(session)
        .await?;
    if result.matched_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

pub(super) async fn write_command(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    super::super::budget::release_unexecuted(store, command, session)
        .await
        .map_err(|error| match error {
            super::super::agent_conversation_store::ApplyError::Driver(error) => {
                ApplyError::Driver(error)
            }
            _ => ApplyError::Domain(CommandLedgerError::Unavailable),
        })?;
    let model = command_update(store, command, expected_revision)?;
    let result = store
        .agent_commands
        .update_one(model.filter, model.update)
        .session(session)
        .await?;
    if result.matched_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

fn command_update(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
) -> Result<UpdateOneModel, ApplyError> {
    // Terminal Trigger projection is completed by the scoped transaction root.
    // Dispatch binding and reconciliation already have dispatch evidence;
    // queued input edits are nonterminal and require no first-message event.
    let mut fields = records::document(command)?;
    fields.remove("_id");
    Ok(UpdateOneModel::builder()
        .namespace(store.agent_commands.namespace())
        .filter(doc! {
            "_id": command.receipt.envelope.command_id.as_str(),
            "channel_history_seal": {"$exists": false},
            "revision": signed(expected_revision, "command revision")
                .map_err(|_| CommandLedgerError::Corrupt)?,
        })
        .update(doc! { "$set": fields })
        .build())
}
