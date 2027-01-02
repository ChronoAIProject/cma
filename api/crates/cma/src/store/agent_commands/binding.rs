use crate::store::credit_admission_rules::command_credit_dispatch;
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use cma_core_store::credit_standing::owner_pause::{
    credit_dispatch_route, credit_dispatch_write_accepted, CreditDispatchRoute,
};
use layer2_core::ids::{AgentId, SandboxId};
use layer2_core::sandbox::agent_io::{
    bind_command_dispatch, AdmittedAgentCommand, AgentCommand, AgentResponseStatus,
    CommandDispatch, CommandFailure, CommandLedgerError, CreditInterruptReservation,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentConversationMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, SandboxStatus};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::super::sandbox_mongo::{record_bson, signed, MongoSandboxStore};
use super::credit_command_kind::command_kind_for_credit;
use super::{records, startup::startup_identity, worker_apply, ApplyError};

mod revive_admission;

pub(in crate::store) const REVIVE_TRIGGER_COMMAND: &str = "op_revive_trigger_command_id";

pub(in crate::store) enum ReviveTriggerOutcome<'a> {
    Published(&'a str),
    RolledBack(&'a CommandFailure),
}

pub(super) async fn admission_document(
    store: &MongoSandboxStore,
    agent: &Document,
    parent: &Document,
    record: &AdmittedAgentCommand,
    pending_startup: bool,
    tx: &mut ClientSession,
) -> Result<Document, ApplyError> {
    let mut document = records::document(record)?;
    document.insert(
        "admitted_at_ms",
        mongodb::bson::DateTime::now().timestamp_millis(),
    );
    if pending_startup {
        records::set_status(&mut document, records::PENDING_STARTUP)?;
        document.insert("startup_operation", startup_identity(agent)?);
    } else if matches!(
        record.receipt.envelope.command,
        AgentCommand::Message { .. }
    ) {
        let (status, field) = match parent
            .get_str("status")
            .map_err(|_| CommandLedgerError::Corrupt)?
        {
            "reviving" => (SandboxStatus::Reviving, "revive_operation"),
            "pausing" => (SandboxStatus::Pausing, "wake_after_pause"),
            _ => return Ok(document),
        };
        let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
            parent
                .get_document("op_lease")
                .map_err(|_| CommandLedgerError::StaleClaim)?
                .clone(),
        )
        .map_err(|_| CommandLedgerError::Corrupt)?;
        let sandbox_id = SandboxId(
            parent
                .get_str("_id")
                .map_err(|_| CommandLedgerError::Corrupt)?
                .into(),
        );
        let operation = CommandReviveOperation {
            sandbox_id: &sandbox_id,
            op_id: &lease.op_id,
            op_fence: lease.op_fence,
        };
        let evidence = if status == SandboxStatus::Pausing {
            let fence = check_fence(&store.sandboxes, tx, sandbox_id.as_str(), lease.op_fence)
                .await
                .map_err(records::guard_error)?;
            if fence != FenceCheck::Current {
                return Err(CommandLedgerError::StaleClaim.into());
            }
            PauseAdmission {
                sandbox_id: &sandbox_id,
                lease: &lease,
            }
            .evidence()?
        } else {
            operation.evidence(store, status, tx).await?
        };
        records::set_status(&mut document, records::ADMITTED)?;
        document.insert(field, evidence);
    }
    Ok(document)
}

pub struct CommandReviveOperation<'a> {
    pub sandbox_id: &'a SandboxId,
    pub op_id: &'a str,
    pub op_fence: u64,
}

/// Stable pause identity even when the supplied lease has changed custody.
pub struct PauseAdmission<'a> {
    pub sandbox_id: &'a SandboxId,
    pub lease: &'a ActiveOpLease,
}

impl PauseAdmission<'_> {
    fn evidence(&self) -> Result<Document, CommandLedgerError> {
        if self.lease.op_kind != MajorOpKind::PauseSandbox
            || self.lease.op_id.is_empty()
            || !(1..=self.lease.op_fence).contains(&self.lease.originating_fence())
        {
            return Err(CommandLedgerError::StaleClaim);
        }
        let key = self
            .lease
            .effect_keys(self.sandbox_id.as_str())
            .supervisor_operation_key("wake_after_pause");
        Ok(doc! {"sandbox_id": self.sandbox_id.as_str(), "admission_key": key.as_str()})
    }
}

pub enum ReviveSettlement {
    Runnable,
    Failed(CommandFailure),
}

impl CommandReviveOperation<'_> {
    async fn evidence(
        &self,
        store: &MongoSandboxStore,
        status: SandboxStatus,
        tx: &mut ClientSession,
    ) -> Result<Document, ApplyError> {
        let op_fence =
            signed(self.op_fence, "revive fence").map_err(|_| CommandLedgerError::Corrupt)?;
        let op_kind =
            record_bson(&MajorOpKind::ReviveSandbox).map_err(|_| CommandLedgerError::Corrupt)?;
        let operation = store
            .sandboxes
            .find_one(doc! {"_id": self.sandbox_id.as_str()})
            .session(tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let lease = match operation.get("op_lease") {
            Some(Bson::Document(lease)) => lease,
            None | Some(Bson::Null) => return Err(CommandLedgerError::StaleClaim.into()),
            _ => return Err(CommandLedgerError::Corrupt.into()),
        };
        let stored_fence = lease
            .get("op_fence")
            .and_then(records::integer)
            .filter(|fence| *fence >= 0)
            .ok_or(CommandLedgerError::Corrupt)?;
        if stored_fence != op_fence
            || self.op_id.is_empty()
            || operation.get_str("status").ok() != Some(status.as_str())
            || lease.get_str("op_id").ok() != Some(self.op_id)
            || lease.get("op_kind") != Some(&op_kind)
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        super::super::sandboxes::read_sandbox(&operation)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        // Takeover advances the write fence while leaving the parked command
        // attached to the original admission.
        let admitted_fence = lease
            .get("admitted_fence")
            .map(|value| records::integer(value).ok_or(CommandLedgerError::Corrupt))
            .transpose()?
            .unwrap_or(op_fence);
        if !(1..=op_fence).contains(&admitted_fence) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(doc! {
            "sandbox_id": self.sandbox_id.as_str(),
            "op_id": self.op_id,
            "op_fence": admitted_fence,
        })
    }
}

impl MongoSandboxStore {
    /// Release commands waiting on this pause after its guarded cancellation
    /// staged Active, while the caller still holds the rollback lease.
    pub(crate) async fn release_cancelled_pause(
        &self,
        tx: &mut ClientSession,
        pause: PauseAdmission<'_>,
    ) -> Result<u64, ApplyError> {
        let evidence = pause.evidence()?;
        let fence =
            signed(pause.lease.op_fence, "pause fence").map_err(|_| CommandLedgerError::Invalid)?;
        let parent = self
            .sandboxes
            .find_one(doc! {"_id": pause.sandbox_id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let lease = parent
            .get_document("op_lease")
            .map_err(|_| CommandLedgerError::StaleClaim)?;
        let retained: ActiveOpLease = mongodb::bson::deserialize_from_document(lease.clone())
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let current = PauseAdmission {
            sandbox_id: pause.sandbox_id,
            lease: &retained,
        };
        if parent.get_str("status").ok() != Some(SandboxStatus::Active.as_str())
            || lease.get("op_fence").and_then(records::integer) != Some(fence)
            || retained.phase != OpExecPhase::FencingRollback
            || retained.op_id != pause.lease.op_id
            || retained.owner_member != pause.lease.owner_member
            || current.evidence()? != evidence
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        super::super::sandboxes::read_sandbox(&parent).map_err(|_| CommandLedgerError::Corrupt)?;

        let filter = doc! {
            "status": records::ADMITTED, "wake_after_pause": evidence,
            "revive_operation": {"$exists": false}, "channel_history_seal": {"$exists": false},
        };
        let mut rows = self
            .agent_commands
            .find(filter.clone())
            .session(&mut *tx)
            .await?;
        let mut released = 0;
        while let Some(row) = rows.next(&mut *tx).await {
            let row = row?;
            let command = records::read(&row)?;
            if row.get("wake_after_pause") != filter.get("wake_after_pause")
                || command.work != Default::default()
                || !matches!(
                    command.receipt.envelope.command,
                    AgentCommand::Message { .. }
                )
            {
                return Err(CommandLedgerError::Corrupt.into());
            }
            let revision = signed(command.revision, "command revision")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            let next = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
            let mut matching = filter.clone();
            matching.insert("_id", command.receipt.envelope.command_id.as_str());
            matching.insert("revision", revision);
            let updated = self
                .agent_commands
                .update_one(
                    matching,
                    doc! {
                        "$set": {"status": "queued", "record.status": "queued",
                            "revision": next, "record.revision": next},
                        "$unset": {"wake_after_pause": ""},
                    },
                )
                .session(&mut *tx)
                .await?;
            if updated.matched_count != 1 {
                return Err(CommandLedgerError::Conflict.into());
            }
            released += 1;
        }
        Ok(released)
    }

    /// Publish readiness or a known failure for commands linked to this
    /// revival. B3 supplies an outcome after its guarded lifecycle write.
    pub async fn settle_revive(
        &self,
        tx: &mut ClientSession,
        op: CommandReviveOperation<'_>,
        agent_id: &AgentId,
        parent_status: SandboxStatus,
        outcome: ReviveSettlement,
    ) -> Result<u64, ApplyError> {
        if !matches!(
            (parent_status, &outcome),
            (SandboxStatus::Active, _) | (SandboxStatus::Paused, ReviveSettlement::Failed(_))
        ) {
            return Err(CommandLedgerError::Invalid.into());
        }
        let evidence = op.evidence(self, parent_status, tx).await?;
        let expected = match (&outcome, parent_status) {
            (ReviveSettlement::Runnable, _) => AgentStatus::Ready,
            (ReviveSettlement::Failed(_), SandboxStatus::Paused) => AgentStatus::Paused,
            (ReviveSettlement::Failed(_), _) => AgentStatus::Failed,
        };
        if revive_agent_status(self, &op, agent_id, tx).await? != expected {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let filter = doc! {
            "agent_id": agent_id.as_str(), "status": records::ADMITTED, "revive_operation": evidence,
        };
        let mut rows = self
            .agent_commands
            .find(filter.clone())
            .sort(doc! {"agent_order": 1})
            .session(&mut *tx)
            .await?;
        let mut settled = 0;
        while let Some(row) = rows.next(&mut *tx).await {
            self.settle_parked_revive_command(tx, row?, filter.clone(), &outcome)
                .await?;
            settled += 1;
        }
        Ok(settled)
    }

    async fn settle_parked_revive_command(
        &self,
        tx: &mut ClientSession,
        row: Document,
        mut filter: Document,
        outcome: &ReviveSettlement,
    ) -> Result<(), ApplyError> {
        let mut command = records::read(&row)?;
        if row.get("revive_operation") != filter.get("revive_operation")
            || command.work.lease.is_some()
            || command.work.dispatch.is_some()
            || command.work.failure.is_some()
            || command.work.observation.is_some()
        {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let revision = command.revision;
        command.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        if let ReviveSettlement::Failed(failure) = outcome {
            command.status = AgentResponseStatus::Failed;
            command.work.failure = Some(failure.clone());
        }
        let mut fields = records::document(&command)?;
        fields.remove("_id");
        let mut update = doc! {"$set": fields};
        if matches!(outcome, ReviveSettlement::Runnable) {
            update.insert(
                "$unset",
                doc! {"revive_operation": "", "wake_after_pause": ""},
            );
        }
        filter.insert("_id", command.receipt.envelope.command_id.as_str());
        filter.insert(
            "revision",
            signed(revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?,
        );
        let updated = self
            .agent_commands
            .update_one(filter, update)
            .session(&mut *tx)
            .await?;
        if updated.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        super::super::budget::release_unexecuted(self, &command, tx).await?;
        Ok(())
    }
}

async fn revive_agent_status(
    store: &MongoSandboxStore,
    operation: &CommandReviveOperation<'_>,
    agent: &AgentId,
    tx: &mut ClientSession,
) -> Result<AgentStatus, ApplyError> {
    let agent = store
        .agents
        .find_one(doc! {"_id": agent.as_str()})
        .session(tx)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    if agent.get_str("sandbox_id").ok() != Some(operation.sandbox_id.as_str()) {
        return Err(CommandLedgerError::NotFound.into());
    }
    super::super::agents::read_agent(&agent)
        .map(|record| record.status)
        .map_err(|_| CommandLedgerError::Corrupt.into())
}

// formal: blocked — Bind the command, lane and dispatch on the original writer session. | MongoDB driver | Route credit authorization through credit_dispatch_route and retain the existing ordinary custody and audit writes. | credit_interrupt_authority_uses_the_committed_target_after_top_up
pub(in crate::store) async fn bind(
    store: &MongoSandboxStore,
    current: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<Option<CommandDispatch>, ApplyError> {
    let credit_fence = mutation
        .execution_fence
        .as_ref()
        .and_then(|fence| fence.credit_interrupt_reservation());
    let Some(claim) = &mutation.command_claim else {
        if credit_fence.is_some() {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        if mutation.retires_ended_interrupt() {
            Box::pin(super::reconcile::retire_ended_interrupt(
                store,
                current,
                latest_turn,
                mutation,
                session,
            ))
            .await?;
        }
        return Ok(None);
    };
    let pending = mutation
        .execution_fence
        .as_ref()
        .and_then(|f| f.pending_interrupt());
    let (mut command, lane, row) = match pending {
        Some(observed) => {
            worker_apply::claim_interrupt(store, current, claim, observed, session).await?
        }
        None => {
            worker_apply::load_claim(store, claim, &layer2_core::now_rfc3339(), session).await?
        }
    };
    if matches!(command.receipt.envelope.command, AgentCommand::Interrupt) {
        super::targeted_control::validate_cancel_dispatch(&row, &command, current)?;
    }
    let cancel = row.get_document("turn_cancel").ok();
    let reservation_marker = cancel.is_some_and(|row| row.contains_key("credit_stop"));
    let dispatch_marker = cancel.is_some_and(|row| row.contains_key("credit_stop_dispatch"));
    let route = match credit_dispatch_route(
        reservation_marker,
        dispatch_marker,
        credit_fence,
        None,
        <CreditInterruptReservation as PartialEq>::eq,
    ) {
        CreditDispatchRoute::ReadReservation => {
            let retained = store
                .read_credit_interrupt_authority_in_session(&command, session)
                .await?
                .map(|authority| authority.into_reservation())
                .transpose()?;
            credit_dispatch_route(
                reservation_marker,
                dispatch_marker,
                credit_fence,
                Some(retained.as_ref()),
                <CreditInterruptReservation as PartialEq>::eq,
            )
        }
        route => route,
    };
    let credit_dispatch = match route {
        CreditDispatchRoute::Ordinary => false,
        CreditDispatchRoute::Credit => true,
        CreditDispatchRoute::ReadReservation | CreditDispatchRoute::Refuse => {
            return Err(CommandLedgerError::StaleClaim.into());
        }
    };
    if command_credit_dispatch(
        command_kind_for_credit(&command.receipt.envelope.command),
        store.credit_standing().is_some(),
    ) {
        let row = store
            .sandboxes
            .find_one(doc! {"_id": current.sandbox_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let parent =
            super::super::sandboxes::read_sandbox(&row).map_err(|_| CommandLedgerError::Corrupt)?;
        if parent.owner != current.owner {
            return Err(CommandLedgerError::NotFound.into());
        }
        super::reserve::check_work_credit(store, session, &parent, None).await?;
    }
    super::super::media_uploads::require_continuation(store, &command.receipt.envelope, session)
        .await?;
    let revision = pending.map_or(command.revision, |observed| observed.revision);
    if let Some(fence) = &mutation.trigger_execution_fence {
        let proof =
            super::super::trigger_first_messages::proof_in_session(store, &command, session)
                .await
                .map_err(|_| CommandLedgerError::Conflict)?;
        fence
            .require_proof(&proof)
            .map_err(|_| CommandLedgerError::Conflict)?;
    }
    let dispatch = bind_command_dispatch(
        &mut command,
        &lane,
        current,
        latest_turn,
        mutation,
        &layer2_core::now_rfc3339(),
    )?;
    if credit_dispatch {
        if pending.is_some() {
            worker_apply::write(store, &command, revision, &lane, session).await?;
        } else {
            worker_apply::write_command(store, &command, revision, session).await?;
        }
        record_credit_dispatch(store, &command, &dispatch, session).await?;
        return Ok(Some(dispatch));
    }
    if command.receipt.envelope.has_guild_launch_authority()
        && matches!(
            command.receipt.envelope.command,
            AgentCommand::Message { .. }
        )
    {
        // The start is taken, and counted, in the transaction that begins
        // the turn. If it cannot be taken the turn does not begin.
        super::super::guild_launch::start::start(store, &command, &dispatch, session).await?;
    }
    let audit = if let Some(fence) = &mutation.execution_fence {
        let evidence = fence
            .authorization_audit()
            .map_err(|_| CommandLedgerError::Conflict)?;
        Some(
            layer2_core::sandbox::agent_io::CommandAuthorizationAudit::new(
                &command,
                layer2_core::sandbox::agent_io::CommandAuthorizationEffect::Dispatch {
                    dispatch: dispatch.clone(),
                },
                vec![evidence],
            )?,
        )
    } else {
        None
    };
    // Only an inline interrupt claim changes the lane. For existing claims,
    // the parent admission fence serializes dispatch with lease takeover.
    if pending.is_some() {
        let audit = audit.as_ref().ok_or(CommandLedgerError::Conflict)?;
        worker_apply::write_interrupt(store, &command, revision, &lane, audit, session).await?;
    } else {
        worker_apply::write_command(store, &command, revision, session).await?;
        if let Some(audit) = audit {
            super::audit::append(store, &audit, session).await?;
        }
    }
    Ok(Some(dispatch))
}

// formal: blocked — Persist the dispatch of the verified internal Interrupt with the original command and claim. | MongoDB driver | Pass the matched count of the guarded dispatch write to credit_dispatch_write_accepted. | credit_interrupt_authority_uses_the_committed_target_after_top_up
async fn record_credit_dispatch(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    dispatch: &CommandDispatch,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let revision = signed(command.revision, "credit interrupt revision")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let dispatch = record_bson(dispatch).map_err(|_| CommandLedgerError::Corrupt)?;
    let write = store
        .agent_commands
        .update_one(
            doc! {
                "_id": command.receipt.envelope.command_id.as_str(),
                "revision": revision,
                "record.work.dispatch": &dispatch,
                "turn_cancel.credit_stop": { "$exists": true },
                "turn_cancel.credit_stop_dispatch": { "$exists": false },
            },
            doc! { "$set": { "turn_cancel.credit_stop_dispatch": dispatch } },
        )
        .session(session)
        .await?;
    if !credit_dispatch_write_accepted(write.matched_count) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(())
}

/// The command identity is part of ambiguous-commit proof. Two identical
/// controls may otherwise have indistinguishable Agent/log receipts.
pub(in crate::store) async fn matches_snapshot(
    store: &MongoSandboxStore,
    dispatch: &CommandDispatch,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let command = store
        .agent_commands
        .find_one(doc! { "_id": dispatch.claim.command_id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let Some(command) = command else {
        return Ok(false);
    };
    let command = records::read(&command).map_err(domain_error)?;
    Ok(command.work.dispatch.as_ref() == Some(dispatch))
}

pub(in crate::store) fn domain_error(error: CommandLedgerError) -> SandboxStoreError {
    match error {
        CommandLedgerError::Corrupt => SandboxStoreError::Corrupt(error.to_string()),
        CommandLedgerError::Unavailable => SandboxStoreError::Unavailable(error.to_string()),
        CommandLedgerError::CreditRestricted => SandboxStoreError::CreditRestricted,
        _ => SandboxStoreError::Conflict,
    }
}
