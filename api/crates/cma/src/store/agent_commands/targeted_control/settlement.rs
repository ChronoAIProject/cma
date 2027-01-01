use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
#[cfg(test)]
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::AgentResponseStatus;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandLedgerError, TargetedControlBinding,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
#[cfg(test)]
use layer2_core::sandbox::AgentOperationDelivery;
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, AgentStatus, SandboxStatus};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{lane_records, records, ApplyError};
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::sandbox_mongo::{record_bson, signed, MongoSandboxStore};

#[cfg(test)]
pub struct TurnInterruptPublication<'a> {
    pub previous_agent: &'a Agent,
    pub agent_fence: u64,
    pub control_id: &'a AgentCommandId,
    pub cutoff: &'a AgentLogEntry,
}

impl MongoSandboxStore {
    /// Settle the exact turn captured before Op 6, after its interruption and
    /// the Paused Agent have been staged in the caller's transaction.
    pub async fn settle_pause_turn(
        &self,
        tx: &mut ClientSession,
        pause: &ActiveOpLease,
        previous: &Agent,
        agent_fence: u64,
        cutoff: &AgentLogEntry,
    ) -> Result<(), ApplyError> {
        let AgentLogKind::TurnInterrupted { turn_sequence } = cutoff.kind else {
            return Err(CommandLedgerError::Invalid.into());
        };
        let generation = previous
            .conversation
            .runtime_generation
            .ok_or(CommandLedgerError::StaleClaim)?;
        if pause.op_kind != MajorOpKind::PauseSandbox
            || cutoff.agent_id != previous.id
            || cutoff.seq <= previous.conversation.last_seq
            || previous.conversation.active_turn != Some(turn_sequence)
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        for (collection, id, fence) in [
            (
                &self.sandboxes,
                previous.sandbox_id.as_str(),
                pause.op_fence,
            ),
            (&self.agents, previous.id.as_str(), agent_fence),
        ] {
            if check_fence(collection, tx, id, fence)
                .await
                .map_err(records::guard_error)?
                != FenceCheck::Current
            {
                return Err(CommandLedgerError::StaleClaim.into());
            }
        }
        let pause_kind = record_bson(&pause.op_kind).map_err(|_| CommandLedgerError::Corrupt)?;
        let parent = self
            .sandboxes
            .find_one(doc! {
                "_id": previous.sandbox_id.as_str(), "status": SandboxStatus::Pausing.as_str(),
                "op_lease.op_id": &pause.op_id, "op_lease.op_kind": pause_kind,
            })
            .projection(doc! {"_id": 1})
            .session(&mut *tx)
            .await?;
        if parent.is_none() {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let row = self
            .agents
            .find_one(doc! {"_id": previous.id.as_str(), "status": AgentStatus::Paused.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let paused =
            crate::store::agents::read_agent(&row).map_err(|_| CommandLedgerError::Corrupt)?;
        if paused.created_at != previous.created_at
            || paused.sandbox_id != previous.sandbox_id
            || paused.owner != previous.owner
            || paused.conversation.conversation_id != previous.conversation.conversation_id
            || paused.conversation.runtime_generation != previous.conversation.runtime_generation
            || paused.conversation.active_turn.is_some()
            || paused.conversation.last_seq < cutoff.seq
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_interrupt_event(self, &row, cutoff, tx).await?;
        self.core().require_turn_budget(self, previous, tx).await?;
        let generation =
            signed(generation, "runtime generation").map_err(|_| CommandLedgerError::Invalid)?;
        let turn_sequence =
            signed(turn_sequence, "turn sequence").map_err(|_| CommandLedgerError::Invalid)?;
        let proof = doc! {
            "op_id": &pause.op_id,
            "op_fence": signed(agent_fence, "Agent fence").map_err(|_| CommandLedgerError::Invalid)?,
            "pause_fence": signed(pause.op_fence, "pause fence").map_err(|_| CommandLedgerError::Invalid)?,
            "event_cursor": signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?,
            "runtime_generation": generation,
            "turn_sequence": turn_sequence,
            "at": &cutoff.appended_at,
        };
        let mut rows = self
            .agent_commands
            .find(doc! {
                "agent_id": previous.id.as_str(),
                "record.receipt.envelope.command.type": "message",
                "record.work.dispatch.turn_sequence": turn_sequence,
                "record.work.dispatch.runtime_generation": generation,
            })
            .limit(2)
            .session(&mut *tx)
            .await?;
        let command = rows.next(&mut *tx).await.transpose()?;
        if rows.next(&mut *tx).await.transpose()?.is_some() {
            return Err(CommandLedgerError::Conflict.into());
        }
        if let Some(row) = command {
            let mut command = records::read(&row)?;
            if command.status.is_terminal() {
                if row.get_document("interruption").ok() != Some(&proof) {
                    return Err(CommandLedgerError::Conflict.into());
                }
            } else {
                if command.work.dispatch.as_ref().is_none_or(|dispatch| {
                    dispatch.operation_sequence > previous.conversation.last_seq
                }) {
                    return Err(CommandLedgerError::Conflict.into());
                }
                let id = previous.id.as_str();
                let lane = self
                    .agent_command_orders
                    .find_one(doc! {"_id": id})
                    .session(&mut *tx)
                    .await?
                    .ok_or(CommandLedgerError::Corrupt)?;
                let mut lane = lane_records::read(&lane, id)?;
                if command.receipt.agent_order > lane.last_order {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                self.core()
                    .interrupt_and_release(self, &mut command, &proof, tx)
                    .await?;
                if lane.lease.as_ref().is_some_and(|lease| {
                    lease.claim.command_id == command.receipt.envelope.command_id
                }) {
                    lane.lease = None;
                    let updated = self
                        .agent_command_orders
                        .update_one(
                            doc! {"_id": id},
                            doc! {"$set": lane_records::fields(&lane)?},
                        )
                        .session(&mut *tx)
                        .await?;
                    if updated.matched_count != 1 {
                        return Err(CommandLedgerError::Conflict.into());
                    }
                }
            }
        }
        // Legacy turns can have a held turn budget without a command row.
        super::super::super::budget::settle_owner_stop(self, previous, &cutoff.appended_at, tx)
            .await?;
        Ok(())
    }

    /// Called by the output publisher after confirmed physical cancellation
    /// and the guarded TurnInterrupted/Ready write in this same session.
    #[cfg(test)]
    pub async fn settle_targeted_interrupt(
        &self,
        tx: &mut ClientSession,
        publication: super::TurnInterruptPublication<'_>,
    ) -> Result<(), ApplyError> {
        let previous = publication.previous_agent;
        let fence = check_fence(
            &self.agents,
            tx,
            previous.id.as_str(),
            publication.agent_fence,
        )
        .await
        .map_err(records::guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let cutoff = publication.cutoff;
        let AgentLogKind::TurnInterrupted { turn_sequence } = cutoff.kind else {
            return Err(CommandLedgerError::Invalid.into());
        };
        let control_id = publication.control_id.as_str();
        let control_row = self
            .agent_commands
            .find_one(doc! {
                "_id": control_id, "agent_id": previous.id.as_str(),
            })
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let mut control = records::read(&control_row)?;
        let (selected, cancel) =
            super::read_turn_cancel(&control_row, &control)?.ok_or(CommandLedgerError::Corrupt)?;
        if selected.agent_created_at != previous.created_at
            || selected.turn_sequence != turn_sequence
            || cutoff.agent_id != previous.id
            || cutoff.seq <= previous.conversation.last_seq
            || previous.conversation.active_turn != Some(turn_sequence)
            || previous.conversation.runtime_generation != Some(cancel.runtime_generation)
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let proof = super::publication::cancel_proof(
            cancel.operation_key,
            publication.agent_fence,
            cancel.runtime_generation,
            turn_sequence,
            cutoff,
        )?;
        if let Some(saved) = control_row.get("turn_cancel_outcome") {
            return if control.status == AgentResponseStatus::Completed
                && saved.as_document() == Some(&proof)
            {
                verify_retained_cutoff(self, &control, &selected, &proof, Some(tx)).await
            } else {
                Err(CommandLedgerError::Conflict.into())
            };
        }
        let agent_row = self
            .agents
            .find_one(doc! {"_id": previous.id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let current = crate::store::agents::read_agent(&agent_row)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if agent_row.get_str("status").ok() != Some(AgentStatus::Ready.as_str())
            || current.created_at != previous.created_at
            || current.sandbox_id != previous.sandbox_id
            || current.owner != previous.owner
            || current.conversation.conversation_id != previous.conversation.conversation_id
            || current.conversation.runtime_generation != previous.conversation.runtime_generation
            || current.conversation.last_seq < cutoff.seq
            || current.conversation.active_turn.is_some()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        // The former reconciler could complete the control on transport
        // delivery alone. Recover only that shape, using the same cutoff and
        // authority checks as a control that is still in progress.
        if control.status.is_terminal() && !can_recover_premature_success(&control, cutoff.seq) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_interrupt_event(self, &agent_row, cutoff, tx).await?;
        self.core().require_turn_budget(self, previous, tx).await?;
        let source_row = self
            .agent_commands
            .find_one(doc! {"_id": selected.response_command_id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let mut response = records::read(&source_row)?;
        selected.validate_response(&control, &response)?;
        if response.status.is_terminal()
            || response.work.dispatch.as_ref().is_none_or(|dispatch| {
                Some(dispatch.runtime_generation) != previous.conversation.runtime_generation
            })
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        super::super::super::budget::settle_owner_stop(self, previous, &cutoff.appended_at, tx)
            .await?;
        self.write_cancel_outcome(&mut control, &mut response, proof, tx)
            .await
    }

    pub(super) async fn write_terminal_control(
        &self,
        control: &mut AdmittedAgentCommand,
        tx: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let Some(dispatch) = &control.work.dispatch else {
            return Err(CommandLedgerError::StaleClaim.into());
        };
        let id = control.receipt.envelope.agent_id.as_str();
        let lane_row = self
            .agent_command_orders
            .find_one(doc! {"_id": id})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&lane_row, id)?;
        if lane
            .lease
            .as_ref()
            .is_some_and(|lease| lease.claim == dispatch.claim)
        {
            lane.lease = None;
        }
        let revision = control.revision;
        control.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        control.work.lease = None;
        self.core()
            .write_command_and_lane(self, control, revision, &lane, tx)
            .await
    }

    pub(super) async fn write_cancel_outcome(
        &self,
        control: &mut AdmittedAgentCommand,
        response: &mut AdmittedAgentCommand,
        proof: Document,
        tx: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.core()
            .interrupt_and_release(self, response, &proof, tx)
            .await?;
        control.status = AgentResponseStatus::Completed;
        self.write_terminal_control(control, tx).await?;
        let updated = self
            .agent_commands
            .update_one(
                doc! {"_id": control.receipt.envelope.command_id.as_str(), "turn_cancel_outcome": {"$exists": false}},
                doc! {"$set": {"turn_cancel_outcome": proof}},
            )
            .session(tx)
            .await?;
        if updated.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
}

#[cfg(test)]
fn can_recover_premature_success(
    control: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    cutoff: u64,
) -> bool {
    control.status == AgentResponseStatus::Completed
        && control.work.dispatch.is_some()
        && control
            .work
            .observation
            .as_ref()
            .is_some_and(|observation| {
                observation.event_cursor < cutoff
                    && matches!(
                        observation.delivery,
                        AgentOperationDelivery::WriteConfirmed
                            | AgentOperationDelivery::ExecutionObserved
                    )
            })
}

pub(super) async fn verify_retained_cutoff(
    store: &MongoSandboxStore,
    control: &AdmittedAgentCommand,
    binding: &TargetedControlBinding,
    outcome: &Document,
    session: Option<&mut ClientSession>,
) -> Result<(), ApplyError> {
    let mut snapshot_session;
    let snapshot = session.is_none();
    let session = match session {
        Some(session) => session,
        None => {
            snapshot_session = store.client.start_session().snapshot(true).await?;
            &mut snapshot_session
        }
    };
    let agent_id = &control.receipt.envelope.agent_id;
    let source_row = store
        .agent_commands
        .find_one(doc! {"_id": binding.response_command_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let source = records::read(&source_row)?;
    binding.validate_response(control, &source)?;
    if source_row.get_str("status").ok() != Some(records::INTERRUPTED)
        || source_row.get_document("interruption").ok() != Some(outcome)
        || source.work.dispatch.as_ref().is_none_or(|dispatch| {
            i64::try_from(dispatch.runtime_generation).ok()
                != outcome.get_i64("runtime_generation").ok()
        })
    {
        return Err(CommandLedgerError::Corrupt.into());
    }
    let agent = store
        .agents
        .find_one(doc! {"_id": agent_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let current =
        crate::store::agents::read_agent(&agent).map_err(|_| CommandLedgerError::Corrupt)?;
    let cutoff = AgentLogEntry {
        agent_id: agent_id.clone(),
        seq: outcome
            .get_i64("event_cursor")
            .ok()
            .and_then(|seq| u64::try_from(seq).ok())
            .ok_or(CommandLedgerError::Corrupt)?,
        appended_at: outcome
            .get_str("at")
            .map_err(|_| CommandLedgerError::Corrupt)?
            .into(),
        kind: AgentLogKind::TurnInterrupted {
            turn_sequence: binding.turn_sequence,
        },
    };
    if current.created_at != binding.agent_created_at || cutoff.seq > current.conversation.last_seq
    {
        return Err(CommandLedgerError::Corrupt.into());
    }
    check_interrupt_event(store, &agent, &cutoff, session, snapshot)
        .await
        .map_err(|error| match error {
            ApplyError::Domain(_) => CommandLedgerError::Corrupt.into(),
            error => error,
        })
}

async fn require_interrupt_event(
    store: &MongoSandboxStore,
    agent: &Document,
    cutoff: &AgentLogEntry,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    check_interrupt_event(store, agent, cutoff, tx, false).await
}

async fn check_interrupt_event(
    store: &MongoSandboxStore,
    agent: &Document,
    cutoff: &AgentLogEntry,
    tx: &mut ClientSession,
    snapshot: bool,
) -> Result<(), ApplyError> {
    use crate::store::agent_log_segments::{read_format, read_head, visit_range, LogRange};
    let segmented = read_format(agent)
        .map_err(|_| CommandLedgerError::Corrupt)?
        .is_some();
    let matches = if segmented {
        let head = read_head(store.logs(), agent, tx, snapshot)
            .await
            .map_err(log_error)?;
        let mut found = false;
        visit_range(
            store.logs(),
            &head,
            LogRange {
                after: cutoff.seq - 1,
                through: cutoff.seq,
                limit: 1,
            },
            tx,
            snapshot,
            |entry| {
                found = &entry == cutoff;
                Ok(())
            },
        )
        .await
        .map_err(log_error)?;
        found
    } else {
        let sequence =
            signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?;
        let row = store
            .agent_log
            .find_one(doc! {"agent_id": cutoff.agent_id.as_str(), "seq": sequence})
            .session(tx)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        crate::store::agent_log::read_entry(&row).map_err(|_| CommandLedgerError::Corrupt)?
            == *cutoff
    };
    if !matches {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(_) => CommandLedgerError::Corrupt.into(),
    }
}
