use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::budget::TurnReservation;
use layer2_core::ids::{AgentCommandId, AgentId};
use layer2_core::sandbox::agent_io::{
    AdmissionReceipt, AgentResponseStatus, CommandFailure, CommandLedgerError,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::AgentStatus;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::super::sandbox_mongo::{record_bson, require_version, signed, MongoSandboxStore};
use super::{records, ApplyError};

pub(super) fn startup_identity(agent: &Document) -> Result<Document, CommandLedgerError> {
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        agent
            .get_document("op_lease")
            .map_err(|_| CommandLedgerError::StaleClaim)?
            .clone(),
    )
    .map_err(|_| CommandLedgerError::Corrupt)?;
    if lease.op_kind != MajorOpKind::StartAgent || lease.op_id.is_empty() || lease.op_fence == 0 {
        return Err(CommandLedgerError::StaleClaim);
    }
    let identity = lease
        .effect_keys(
            agent
                .get_str("_id")
                .map_err(|_| CommandLedgerError::Corrupt)?,
        )
        .supervisor_operation_key("open_agent_complete");
    Ok(doc! {"op_id": lease.op_id, "admission_key": identity.as_str()})
}

fn startup_effect_identity(agent: &Document) -> Result<Document, CommandLedgerError> {
    let has_recoveries = agent
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .and_then(|work| work.get_array("worktree_recoveries"))
        .is_ok_and(|recoveries| !recoveries.is_empty());
    if !has_recoveries {
        return startup_identity(agent);
    }
    let current =
        super::super::agents::read_agent(agent).map_err(|_| CommandLedgerError::Corrupt)?;
    let lease = current
        .operation_lease()
        .ok_or(CommandLedgerError::StaleClaim)?;
    if lease.op_kind != MajorOpKind::StartAgent {
        return Err(CommandLedgerError::StaleClaim);
    }
    crate::store::startup_open::startup_command_operation(agent, &current, lease)
        .map_err(|_| CommandLedgerError::Corrupt)
}

pub(super) async fn verify_startup_replay(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    command: &Document,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    let agent = store
        .agents
        .find_one(doc! {"_id": agent_id.as_str()})
        .projection(doc! {"op_lease": 1})
        .session(tx)
        .await?
        .ok_or(CommandLedgerError::StaleClaim)?;
    let startup = startup_identity(&agent)?;
    if command.get_document("startup_operation").ok() != Some(&startup) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(())
}

impl MongoSandboxStore {
    /// Reconcile a startup failure after the transaction cleared the live
    /// lease. The retained fence and original command identity must match.
    pub(crate) async fn startup_failure_matches(
        &self,
        tx: &mut ClientSession,
        startup: &Document,
        agent_fence: u64,
        receipt: &AdmissionReceipt,
        hold: Option<&str>,
        failure: &CommandFailure,
    ) -> Result<bool, ApplyError> {
        let Some(agent) = failed_startup_agent(self, tx, agent_fence, receipt, hold).await? else {
            return Ok(false);
        };
        let agent_id = receipt.envelope.agent_id.as_str();
        let command_id = receipt.envelope.command_id.as_str();
        let fence = signed(agent_fence, "startup failure fence")
            .map_err(|_| CommandLedgerError::Invalid)?;
        let Some(row) = self
            .agent_commands
            .find_one(doc! {
                "_id": command_id, "agent_id": agent_id, "startup_operation": startup,
                "startup_failure_fence": fence, "status": "failed",
            })
            .session(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
        if row.get_document("startup_operation").ok() != Some(startup)
            || row.get_str("status").ok() != Some("failed")
            || !startup_failure_fence_matches(&row, fence)
        {
            return Ok(false);
        }
        let command = records::read(&row)?;
        if &command.receipt != receipt || command.work.failure.as_ref() != Some(failure) {
            return Ok(false);
        }
        match require_startup_hold(self, tx, &agent, command_id, hold, true).await {
            Ok(()) => Ok(true),
            Err(ApplyError::Domain(CommandLedgerError::StaleClaim)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Settle the original first prompt after the caller publishes Failed
    /// following confirmed startup rollback in this session.
    pub async fn settle_startup_failure(
        &self,
        tx: &mut ClientSession,
        agent_fence: u64,
        receipt: &AdmissionReceipt,
        hold: Option<&str>,
        failure: &CommandFailure,
    ) -> Result<(), ApplyError> {
        let agent_id = receipt.envelope.agent_id.as_str();
        let command_id = receipt.envelope.command_id.as_str();
        let agent = failed_startup_agent(self, tx, agent_fence, receipt, hold)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let startup = startup_effect_identity(&agent)?;
        let row = self
            .agent_commands
            .find_one(doc! {"_id": command_id, "agent_id": agent_id, "startup_operation": &startup})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let mut command = records::read(&row)?;
        if row.get_document("startup_operation").ok() != Some(&startup)
            || &command.receipt != receipt
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let fence = signed(agent_fence, "startup failure fence")
            .map_err(|_| CommandLedgerError::Invalid)?;
        let replay = command.status == AgentResponseStatus::Failed
            && startup_failure_fence_matches(&row, fence)
            && command.work.failure.as_ref() == Some(failure);
        if !replay
            && (row.get_str("status").ok() != Some(records::PENDING_STARTUP)
                || row.contains_key("startup_failure_fence")
                || command.status != AgentResponseStatus::Queued
                || command.work != Default::default())
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_startup_hold(self, tx, &agent, command_id, hold, replay).await?;
        if replay {
            return Ok(());
        }
        let revision = signed(command.revision, "command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        command.revision = command
            .revision
            .checked_add(1)
            .ok_or(CommandLedgerError::Corrupt)?;
        command.status = AgentResponseStatus::Failed;
        command.work.failure = Some(failure.clone());
        let mut fields = records::document(&command)?;
        fields.remove("_id");
        fields.insert("startup_failure_fence", fence);
        let updated = self
            .agent_commands
            .update_one(
                doc! {"_id": command_id, "revision": revision,
                "status": records::PENDING_STARTUP, "startup_operation": startup},
                doc! {"$set": fields},
            )
            .session(&mut *tx)
            .await?;
        if updated.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        super::super::budget::release_unexecuted(self, &command, tx).await?;
        Ok(())
    }

    /// Release the original first prompt after the caller publishes Ready at
    /// the startup fence. Keeping the receipt prevents a second reservation.
    pub async fn release_startup(
        &self,
        tx: &mut ClientSession,
        agent_id: &AgentId,
        command_id: &AgentCommandId,
        agent_fence: u64,
    ) -> Result<(), ApplyError> {
        let fence = check_fence(&self.agents, tx, agent_id.as_str(), agent_fence)
            .await
            .map_err(records::guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let agent = self
            .agents
            .find_one(doc! {"_id": agent_id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let row = self
            .agent_commands
            .find_one(doc! {"_id": command_id.as_str(), "agent_id": agent_id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let command = records::read(&row)?;
        let startup = startup_effect_identity(&agent)?;
        if row.get_document("startup_operation").ok() != Some(&startup) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        if row.get_str("status").ok() != Some(records::PENDING_STARTUP) {
            return if row.get_i64("startup_release_fence").ok()
                == Some(
                    signed(agent_fence, "startup fence")
                        .map_err(|_| CommandLedgerError::Invalid)?,
                ) {
                Ok(())
            } else {
                Err(CommandLedgerError::StaleClaim.into())
            };
        }
        if agent.get_str("status").ok() != Some(AgentStatus::Ready.as_str())
            || command.status != AgentResponseStatus::Queued
            || command.work.lease.is_some()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let revision = signed(command.revision, "command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let next = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        let fence =
            signed(agent_fence, "startup fence").map_err(|_| CommandLedgerError::Invalid)?;
        let result = self
            .agent_commands
            .update_one(
                doc! {"_id": command_id.as_str(), "status": records::PENDING_STARTUP,
                "revision": revision, "startup_operation": startup},
                doc! {"$set": {
                    "status": "queued",
                    "record.status": "queued",
                    "revision": next,
                    "record.revision": next,
                    "startup_release_fence": fence,
                }},
            )
            .session(tx)
            .await?;
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
}

async fn failed_startup_agent(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    agent_fence: u64,
    receipt: &AdmissionReceipt,
    hold: Option<&str>,
) -> Result<Option<Document>, ApplyError> {
    let agent_id = receipt.envelope.agent_id.as_str();
    if check_fence(&store.agents, tx, agent_id, agent_fence)
        .await
        .map_err(records::guard_error)?
        != FenceCheck::Current
    {
        return Ok(None);
    }
    let expected_receipt = record_bson(&Some(receipt)).map_err(|_| CommandLedgerError::Invalid)?;
    let expected_hold = record_bson(&hold).map_err(|_| CommandLedgerError::Invalid)?;
    let agent = store
        .agents
        .find_one(doc! {"_id": agent_id, "status": "failed"})
        .session(tx)
        .await?;
    Ok(agent.filter(|row| {
        row.get_str("status").ok() == Some(AgentStatus::Failed.as_str())
            && row.get("startup_command") == Some(&expected_receipt)
            && row.get("startup_command_hold") == Some(&expected_hold)
    }))
}

fn startup_failure_fence_matches(row: &Document, fence: i64) -> bool {
    row.get("startup_failure_fence").and_then(records::integer) == Some(fence)
}

async fn require_startup_hold(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    agent: &Document,
    command_id: &str,
    hold: Option<&str>,
    settled: bool,
) -> Result<(), ApplyError> {
    let key = format!("command:{command_id}");
    let row = store
        .model_budget
        .find_one(doc! {"_id": &key})
        .session(tx)
        .await?;
    match (hold, row) {
        (None, None) => Ok(()),
        (Some(expected), Some(row)) if expected == key => {
            require_version(&row).map_err(|_| CommandLedgerError::Corrupt)?;
            let record = row
                .get_document("record")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            let reservation: TurnReservation = record
                .get("reservation")
                .cloned()
                .and_then(|value| mongodb::bson::deserialize_from_bson(value).ok())
                .ok_or(CommandLedgerError::StaleClaim)?;
            let mut unexecuted =
                TurnReservation::new(reservation.policy.clone(), reservation.last_usage_at);
            unexecuted.settled = settled;
            if record.get_str("agent_id").ok()
                != Some(
                    agent
                        .get_str("_id")
                        .map_err(|_| CommandLedgerError::Corrupt)?,
                )
                || record.get_str("owner").ok()
                    != Some(
                        agent
                            .get_str("owner")
                            .map_err(|_| CommandLedgerError::Corrupt)?,
                    )
                || ["turn_sequence", "runtime_generation", "certification"]
                    .into_iter()
                    .any(|field| record.get(field).is_some_and(|value| value != &Bson::Null))
                || reservation.policy.validate().is_err()
                || reservation != unexecuted
            {
                return Err(CommandLedgerError::StaleClaim.into());
            }
            Ok(())
        }
        _ => Err(CommandLedgerError::StaleClaim.into()),
    }
}
