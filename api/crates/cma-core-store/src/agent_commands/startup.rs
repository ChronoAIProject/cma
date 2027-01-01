//! Settle or release the first prompt of an Agent together with its startup.

use cma_kit_mongo::{record_bson, require_version, signed};
use layer2_core::{
    budget::TurnReservation,
    ids::{AgentCommandId, AgentId},
    sandbox::{
        agent_io::{AdmissionReceipt, AgentResponseStatus, CommandFailure, CommandLedgerError},
        lifecycle::{ActiveOpLease, MajorOpKind},
        AgentStatus,
    },
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use super::{records, unfinished_settlement::CommandSettlementEffects, ApplyError};
use crate::{
    sandbox_storage::agent_records::{read_agent, AgentRowRepairs},
    startup_open::startup_command_operation,
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    agent_failed_startup, failure_is_recorded, failure_step, hold_check, hold_use,
    prompt_belongs_to_startup, release_step, startup_lease_is_usable, FailureStep, HoldCheck,
    HoldUse, ReadyPrompt, ReleaseStep, StoredHold, WaitingPrompt,
};

// formal: core — Derive the startup identity of a first prompt from the Agent's own start operation. | BSON Document and deterministic operation key | Decode the lease first; a missing lease is a stale claim and an unreadable one corruption. | agent_commands::startup::rules::startup_lease_is_usable
pub fn startup_identity(agent: &Document) -> Result<Document, CommandLedgerError> {
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        agent
            .get_document("op_lease")
            .map_err(|_| CommandLedgerError::StaleClaim)?
            .clone(),
    )
    .map_err(|_| CommandLedgerError::Corrupt)?;
    if !startup_lease_is_usable(
        lease.op_kind == MajorOpKind::StartAgent,
        false,
        &lease.op_id,
        lease.op_fence,
    ) {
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

// formal: core — Derive the startup identity that the prompt keeps through a Worktree recovery. | BSON Document and Agent codec | Without a recovery use the Agent's own operation; with one decode the Agent and take the identity of its origin. | agent_commands::startup::rules::startup_lease_is_usable
fn startup_effect_identity(
    agent: &Document,
    repairs: AgentRowRepairs,
) -> Result<Document, CommandLedgerError> {
    let has_recoveries = agent
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .and_then(|work| work.get_array("worktree_recoveries"))
        .is_ok_and(|recoveries| !recoveries.is_empty());
    if !has_recoveries {
        return startup_identity(agent);
    }
    let current = read_agent(agent, repairs).map_err(|_| CommandLedgerError::Corrupt)?;
    let lease = current
        .operation_lease()
        .ok_or(CommandLedgerError::StaleClaim)?;
    if !startup_lease_is_usable(
        lease.op_kind == MajorOpKind::StartAgent,
        has_recoveries,
        &lease.op_id,
        lease.op_fence,
    ) {
        return Err(CommandLedgerError::StaleClaim);
    }
    startup_command_operation(agent, &current, lease).map_err(|_| CommandLedgerError::Corrupt)
}

// formal: no decision — Compare the startup stored with a prompt by the equality of its BSON document.
fn names_startup(command: &Document, startup: &Document) -> bool {
    command.get_document("startup_operation").ok() == Some(startup)
}

impl CoreStore {
    // formal: core — Require that a replayed first prompt still belongs to the startup of its Agent. | MongoDB driver and BSON | Read only the lease of the Agent; a missing Agent is a stale claim. | agent_commands::startup::rules::prompt_belongs_to_startup
    pub async fn require_startup_replay(
        &self,
        agent_id: &AgentId,
        command: &Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let agent = self
            .agents()
            .find_one(doc! {"_id": agent_id.as_str()})
            .projection(doc! {"op_lease": 1})
            .session(session)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let startup = startup_identity(&agent)?;
        if !prompt_belongs_to_startup(names_startup(command, &startup), None) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        Ok(())
    }

    /// Reconcile a startup failure after the transaction cleared the live
    /// lease. The retained fence and original command identity must match.
    // formal: core — Report whether exactly this startup failure is stored with its prompt, Agent and budget hold. | MongoDB driver and command ledger | A missing row, a foreign one and a stale hold are all reported as no; every other refusal is passed forward. Also decided by agent_commands::startup::rules::prompt_belongs_to_startup. | agent_commands::startup::rules::failure_is_recorded
    pub async fn startup_failure_is_stored(
        &self,
        effects: &impl CommandSettlementEffects,
        startup: &Document,
        agent_fence: u64,
        (receipt, hold): (&AdmissionReceipt, Option<&str>),
        failure: &CommandFailure,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let Some(agent) = self
            .failed_startup_agent(effects, agent_fence, receipt, hold, session)
            .await?
        else {
            return Ok(false);
        };
        let agent_id = receipt.envelope.agent_id.as_str();
        let command_id = receipt.envelope.command_id.as_str();
        let fence = failure_fence(agent_fence)?;
        let Some(row) = self
            .command_rows()
            .find_one(doc! {
                "_id": command_id, "agent_id": agent_id, "startup_operation": startup,
                "startup_failure_fence": fence, "status": "failed",
            })
            .session(&mut *session)
            .await?
        else {
            return Ok(false);
        };
        // The raw row is refused before its command is decoded.
        let failed = row.get_str("status").ok() == Some("failed");
        let recorded = |same_failure| {
            failure_is_recorded(failed, stored_failure_fence(&row), fence, same_failure)
        };
        if !prompt_belongs_to_startup(names_startup(&row, startup), None) {
            return Ok(false);
        }
        if !recorded(None) {
            return Ok(false);
        }
        let command = records::read(&row)?;
        if !prompt_belongs_to_startup(true, Some(&command.receipt == receipt)) {
            return Ok(false);
        }
        if !recorded(Some(command.work.failure.as_ref() == Some(failure))) {
            return Ok(false);
        }
        match require_startup_hold(effects, &agent, command_id, hold, true, session).await {
            Ok(()) => Ok(true),
            Err(ApplyError::Domain(CommandLedgerError::StaleClaim)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Settle the original first prompt after the caller publishes Failed
    /// following confirmed startup rollback in this session.
    // formal: core — Fail the first prompt of a rolled back startup once, and release its unused hold. | MongoDB driver and command ledger | Require the failed Agent, the prompt with its receipt and the budget hold in this order, then write the prompt under its revision. Every refusal is passed forward. Also decided by agent_commands::startup::rules::prompt_belongs_to_startup, agent_commands::startup::rules::failure_is_recorded, worktrees::rules::cas_matched_one. | agent_commands::startup::rules::failure_step
    pub async fn fail_startup_prompt(
        &self,
        effects: &impl CommandSettlementEffects,
        agent_fence: u64,
        (receipt, hold): (&AdmissionReceipt, Option<&str>),
        failure: &CommandFailure,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let agent_id = receipt.envelope.agent_id.as_str();
        let command_id = receipt.envelope.command_id.as_str();
        let agent = self
            .failed_startup_agent(effects, agent_fence, receipt, hold, session)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let startup = startup_effect_identity(&agent, effects.agent_row_repairs())?;
        let row = self
            .command_rows()
            .find_one(doc! {"_id": command_id, "agent_id": agent_id, "startup_operation": &startup})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let mut command = records::read(&row)?;
        if !prompt_belongs_to_startup(
            names_startup(&row, &startup),
            Some(&command.receipt == receipt),
        ) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let fence = failure_fence(agent_fence)?;
        let step = failure_step(
            failure_is_recorded(
                command.status == AgentResponseStatus::Failed,
                stored_failure_fence(&row),
                fence,
                Some(command.work.failure.as_ref() == Some(failure)),
            ),
            WaitingPrompt {
                pending: row.get_str("status").ok() == Some(records::PENDING_STARTUP),
                fenced: row.contains_key("startup_failure_fence"),
                queued: command.status == AgentResponseStatus::Queued,
                untouched: command.work == Default::default(),
            },
        );
        let settled = match step {
            FailureStep::Confirm => true,
            FailureStep::Write => false,
            FailureStep::Refuse => return Err(CommandLedgerError::StaleClaim.into()),
        };
        require_startup_hold(effects, &agent, command_id, hold, settled, session).await?;
        if settled {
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
            .command_rows()
            .update_one(
                doc! {"_id": command_id, "revision": revision,
                "status": records::PENDING_STARTUP, "startup_operation": startup},
                doc! {"$set": fields},
            )
            .session(&mut *session)
            .await?;
        if !cas_matched_one(updated.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        effects.release_ended_budget(&command, session).await
    }

    /// Release the original first prompt after the caller publishes Ready at
    /// the startup fence. Keeping the receipt prevents a second reservation.
    // formal: core — Queue the first prompt of a ready Agent once under its startup fence. | MongoDB driver and command ledger | Require the fence, the Agent, the prompt and its startup in this order, then write the prompt under its revision. Every refusal is passed forward. Also decided by agent_commands::startup::rules::prompt_belongs_to_startup, worktrees::rules::cas_matched_one. | agent_commands::startup::rules::release_step
    pub async fn release_startup_prompt(
        &self,
        effects: &impl CommandSettlementEffects,
        agent_id: &AgentId,
        command_id: &AgentCommandId,
        agent_fence: u64,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        if !effects
            .holds_agent_fence(agent_id, agent_fence, session)
            .await?
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let agent = self
            .agents()
            .find_one(doc! {"_id": agent_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let row = self
            .command_rows()
            .find_one(doc! {"_id": command_id.as_str(), "agent_id": agent_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let command = records::read(&row)?;
        let startup = startup_effect_identity(&agent, effects.agent_row_repairs())?;
        if !prompt_belongs_to_startup(names_startup(&row, &startup), None) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let fence =
            signed(agent_fence, "startup fence").map_err(|_| CommandLedgerError::Invalid)?;
        let prompt = ReadyPrompt {
            pending: row.get_str("status").ok() == Some(records::PENDING_STARTUP),
            released_at: row.get_i64("startup_release_fence").ok(),
            agent_ready: agent.get_str("status").ok() == Some(AgentStatus::Ready.as_str()),
            queued: command.status == AgentResponseStatus::Queued,
            leased: command.work.lease.is_some(),
        };
        match release_step(prompt, fence) {
            ReleaseStep::Confirm => return Ok(()),
            ReleaseStep::Refuse => return Err(CommandLedgerError::StaleClaim.into()),
            ReleaseStep::Write => {}
        }
        let revision = signed(command.revision, "command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let next = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        let result = self
            .command_rows()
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
            .session(session)
            .await?;
        if !cas_matched_one(result.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Find the Agent whose startup failed under this fence with this prompt and hold. | MongoDB driver and BSON | A lost fence and a foreign row are both reported as absent. | agent_commands::startup::rules::agent_failed_startup
    async fn failed_startup_agent(
        &self,
        effects: &impl CommandSettlementEffects,
        agent_fence: u64,
        receipt: &AdmissionReceipt,
        hold: Option<&str>,
        session: &mut ClientSession,
    ) -> Result<Option<Document>, ApplyError> {
        let agent_id = &receipt.envelope.agent_id;
        if !effects
            .holds_agent_fence(agent_id, agent_fence, session)
            .await?
        {
            return Ok(None);
        }
        let expected_receipt =
            record_bson(&Some(receipt)).map_err(|_| CommandLedgerError::Invalid)?;
        let expected_hold = record_bson(&hold).map_err(|_| CommandLedgerError::Invalid)?;
        let agent = self
            .agents()
            .find_one(doc! {"_id": agent_id.as_str(), "status": "failed"})
            .session(session)
            .await?;
        Ok(agent.filter(|row| {
            agent_failed_startup(
                row.get_str("status").ok() == Some(AgentStatus::Failed.as_str()),
                row.get("startup_command") == Some(&expected_receipt),
                row.get("startup_command_hold") == Some(&expected_hold),
            )
        }))
    }
}

// formal: no decision — Encode the startup fence; one that MongoDB cannot hold is invalid.
fn failure_fence(agent_fence: u64) -> Result<i64, CommandLedgerError> {
    signed(agent_fence, "startup failure fence").map_err(|_| CommandLedgerError::Invalid)
}

// formal: no decision — Read the stored failure fence in either integer width.
fn stored_failure_fence(row: &Document) -> Option<i64> {
    row.get("startup_failure_fence").and_then(records::integer)
}

// formal: core — Require that a prompt has no budget hold, or exactly its own unused one. | MongoDB driver, BSON and budget policy | Read the row once and decode it only for a comparison; the owner is read only for the same Agent. An unreadable row is corruption and a foreign or used one a stale claim. Also decided by agent_commands::startup::rules::hold_use. | agent_commands::startup::rules::hold_check
async fn require_startup_hold(
    effects: &impl CommandSettlementEffects,
    agent: &Document,
    command_id: &str,
    hold: Option<&str>,
    settled: bool,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let key = format!("command:{command_id}");
    let row = effects.budget_row(&key, session).await?;
    let row = match (hold_check(hold, row.is_some(), &key), row) {
        (HoldCheck::Without, _) => return Ok(()),
        (HoldCheck::Compare, Some(row)) => row,
        (HoldCheck::Compare | HoldCheck::Refuse, _) => {
            return Err(CommandLedgerError::StaleClaim.into())
        }
    };
    require_version(&row, DOCUMENT_SCHEMA_VERSION).map_err(|_| CommandLedgerError::Corrupt)?;
    let record = row
        .get_document("record")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let reservation: TurnReservation = record
        .get("reservation")
        .cloned()
        .and_then(|value| mongodb::bson::deserialize_from_bson(value).ok())
        .ok_or(CommandLedgerError::StaleClaim)?;
    let mut unused = TurnReservation::new(reservation.policy.clone(), reservation.last_usage_at);
    unused.settled = settled;
    let text = |row: &Document, field: &str| {
        row.get_str(field)
            .map(str::to_owned)
            .map_err(|_| CommandLedgerError::Corrupt)
    };
    let agent_id = text(agent, "_id")?;
    let bound = |field| record.get(field).is_some_and(|value| value != &Bson::Null);
    let hold = StoredHold {
        agent: record.get_str("agent_id").ok(),
        owner: record.get_str("owner").ok(),
        turn: bound("turn_sequence"),
        generation: bound("runtime_generation"),
        certification: bound("certification"),
        valid_policy: reservation.policy.validate().is_ok(),
        unchanged: reservation == unused,
    };
    let mut state = hold_use(hold, &agent_id, None);
    if state == HoldUse::ReadOwner {
        state = hold_use(hold, &agent_id, Some(&text(agent, "owner")?));
    }
    if state != HoldUse::Unused {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(())
}
