use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::ids::{AgentCommandId, AgentId, SandboxId};
use layer2_core::sandbox::agent_io::{
    bind_command_dispatch, AdmissionReceipt, AdmittedAgentCommand, AgentResponseStatus,
    CommandDispatch, CommandFailure, CommandLedgerError,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::{AgentConversationMutation, SandboxStoreError};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::super::sandbox_mongo::{record_bson, signed, MongoSandboxStore};
use super::{records, worker_apply, ApplyError};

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

pub(super) async fn admission_document(
    store: &MongoSandboxStore,
    agent: &Document,
    parent: &Document,
    record: &AdmittedAgentCommand,
    pending_startup: bool,
    tx: &mut ClientSession,
) -> Result<Document, ApplyError> {
    use layer2_core::sandbox::agent_io::AgentCommand;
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
        if self.lease.op_kind != MajorOpKind::PauseSandbox {
            return Err(CommandLedgerError::StaleClaim);
        }
        let key = self
            .lease
            .effect_keys(self.sandbox_id.as_str())
            .supervisor_operation_key("wake_after_pause");
        Ok(doc! {"sandbox_id": self.sandbox_id.as_str(), "admission_key": key.as_str()})
    }
}

#[allow(dead_code, reason = "Published before the B3 revive transaction")]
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
        let fence = check_fence(
            &store.sandboxes,
            tx,
            self.sandbox_id.as_str(),
            self.op_fence,
        )
        .await
        .map_err(records::guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let op_fence =
            signed(self.op_fence, "revive fence").map_err(|_| CommandLedgerError::Corrupt)?;
        let op_kind =
            record_bson(&MajorOpKind::ReviveSandbox).map_err(|_| CommandLedgerError::Corrupt)?;
        let operation = store
            .sandboxes
            .find_one(doc! {
                "_id": self.sandbox_id.as_str(), "status": status.as_str(),
                "op_lease.op_id": self.op_id, "op_lease.op_kind": op_kind,
                "op_lease.op_fence": op_fence,
            })
            .projection(doc! {"op_lease.admitted_fence": 1})
            .session(tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        // Takeover advances the write fence while leaving the parked command
        // attached to the original admission.
        let admitted_fence = operation
            .get_document("op_lease")
            .ok()
            .and_then(|lease| lease.get("admitted_fence"))
            .map(|value| value.as_i64().ok_or(CommandLedgerError::Corrupt))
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
    /// Attach an admitted command to the retained-image revival owned by B3.
    /// Both writes must use the session that reserves the command's budget.
    #[allow(dead_code, reason = "Published before the B3 revive transaction")]
    pub async fn park_for_revive(
        &self,
        tx: &mut ClientSession,
        op: CommandReviveOperation<'_>,
        command: AdmittedAgentCommand,
        paused_after: Option<PauseAdmission<'_>>,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        if command.status != AgentResponseStatus::Queued || command.work != Default::default() {
            return Err(CommandLedgerError::Conflict.into());
        }
        let evidence = op.evidence(self, SandboxStatus::Reviving, tx).await?;
        let mut prior = doc! {"status": "queued"};
        if let Some(pause) = paused_after {
            if pause.sandbox_id != op.sandbox_id
                || pause.lease.op_id == op.op_id
                || pause.lease.op_fence >= op.op_fence
            {
                return Err(CommandLedgerError::StaleClaim.into());
            }
            prior = doc! {
                "status": records::ADMITTED,
                "wake_after_pause": pause.evidence()?,
            };
        }
        prior.extend(doc! {
            "_id": command.receipt.envelope.command_id.as_str(),
            "revision": signed(command.revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?,
            "revive_operation": {"$exists": false},
            "channel_history_seal": {"$exists": false},
        });
        let row = self
            .agent_commands
            .find_one(prior.clone())
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        let mut elected = records::read(&row)?;
        if elected != command
            || !matches!(
                elected.receipt.envelope.command,
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
            )
        {
            return Err(CommandLedgerError::Conflict.into());
        }
        revive_agent_status(self, &op, &elected.receipt.envelope.agent_id, tx).await?;
        elected.revision = elected
            .revision
            .checked_add(1)
            .ok_or(CommandLedgerError::Corrupt)?;
        let revision = signed(elected.revision, "command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let result = self
            .agent_commands
            .update_one(
                prior,
                doc! {"$set": {
                    "status": records::ADMITTED, "record.status": records::ADMITTED,
                    "revision": revision, "record.revision": revision, "revive_operation": evidence,
                }},
            )
            .session(tx)
            .await?;
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(elected)
    }

    /// Publish readiness or a known failure for commands linked to this
    /// revival. B3 supplies an outcome after its guarded lifecycle write.
    #[allow(dead_code, reason = "Published before the B3 revive transaction")]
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
        use layer2_core::sandbox::lifecycle::AgentStatus;
        let expected = match (&outcome, parent_status) {
            (ReviveSettlement::Runnable, _) => AgentStatus::Ready,
            (ReviveSettlement::Failed(_), SandboxStatus::Paused) => AgentStatus::Paused,
            (ReviveSettlement::Failed(_), _) => AgentStatus::Failed,
        };
        if revive_agent_status(self, &op, agent_id, tx).await? != expected {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let mut filter = doc! {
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
            let mut command = records::read(&row?)?;
            if command.work != Default::default() {
                return Err(CommandLedgerError::Corrupt.into());
            }
            let revision = command.revision;
            command.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
            if let ReviveSettlement::Failed(failure) = &outcome {
                command.status = AgentResponseStatus::Failed;
                command.work.failure = Some(failure.clone());
            }
            let mut fields = records::document(&command)?;
            fields.remove("_id");
            filter.insert("_id", command.receipt.envelope.command_id.as_str());
            filter.insert(
                "revision",
                signed(revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?,
            );
            let updated = self
                .agent_commands
                .update_one(filter.clone(), doc! {"$set": fields})
                .session(&mut *tx)
                .await?;
            if updated.matched_count != 1 {
                return Err(CommandLedgerError::Conflict.into());
            }
            super::super::budget::release_unexecuted(self, &command, tx).await?;
            settled += 1;
        }
        Ok(settled)
    }

    /// Settle the original first prompt after the caller publishes Failed
    /// following confirmed startup rollback in this session.
    #[allow(
        dead_code,
        reason = "Published before the C3 startup rollback transaction"
    )]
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
        let fence = check_fence(&self.agents, tx, agent_id, agent_fence)
            .await
            .map_err(records::guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let agent = self
            .agents
            .find_one(doc! {"_id": agent_id, "status": "failed"})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let expected_receipt =
            record_bson(&Some(receipt)).map_err(|_| CommandLedgerError::Invalid)?;
        let expected_hold = record_bson(&hold).map_err(|_| CommandLedgerError::Invalid)?;
        if agent.get("startup_command") != Some(&expected_receipt)
            || agent.get("startup_command_hold") != Some(&expected_hold)
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let startup = startup_identity(&agent)?;
        let row = self
            .agent_commands
            .find_one(doc! {"_id": command_id, "agent_id": agent_id, "startup_operation": &startup})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let mut command = records::read(&row)?;
        if &command.receipt != receipt {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let fence = signed(agent_fence, "startup failure fence")
            .map_err(|_| CommandLedgerError::Invalid)?;
        let replay = command.status == AgentResponseStatus::Failed
            && row.get_i64("startup_failure_fence").ok() == Some(fence)
            && command.work.failure.as_ref() == Some(failure);
        if !replay
            && (row.get_str("status").ok() != Some(records::PENDING_STARTUP)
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
    #[allow(dead_code, reason = "Published before the C3b startup transaction")]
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
            .projection(doc! {"status": 1, "op_lease": 1})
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
        let startup = startup_identity(&agent)?;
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
        if agent.get_str("status").ok()
            != Some(layer2_core::sandbox::lifecycle::AgentStatus::Ready.as_str())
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
            let record = row
                .get_document("record")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            let reservation = record
                .get_document("reservation")
                .map_err(|_| CommandLedgerError::Corrupt)?;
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
                || reservation.get_bool("settled").ok() != Some(settled)
            {
                return Err(CommandLedgerError::StaleClaim.into());
            }
            Ok(())
        }
        _ => Err(CommandLedgerError::StaleClaim.into()),
    }
}

async fn revive_agent_status(
    store: &MongoSandboxStore,
    operation: &CommandReviveOperation<'_>,
    agent: &AgentId,
    tx: &mut ClientSession,
) -> Result<layer2_core::sandbox::lifecycle::AgentStatus, ApplyError> {
    let agent = store
        .agents
        .find_one(doc! {
            "_id": agent.as_str(), "sandbox_id": operation.sandbox_id.as_str(),
        })
        .projection(doc! {"status": 1})
        .session(tx)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    let status = agent.get("status").ok_or(CommandLedgerError::Corrupt)?;
    mongodb::bson::deserialize_from_bson(status.clone())
        .map_err(|_| CommandLedgerError::Corrupt.into())
}

pub(in crate::store) async fn bind(
    store: &MongoSandboxStore,
    current: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<Option<CommandDispatch>, ApplyError> {
    let Some(claim) = &mutation.command_claim else {
        return Ok(None);
    };
    let now = layer2_core::now_rfc3339();
    let (mut command, lane) = worker_apply::load_claim(store, claim, &now, session).await?;
    super::super::media_uploads::require_continuation(store, &command.receipt.envelope, session)
        .await?;
    let revision = command.revision;
    if let Some(fence) = &mutation.trigger_execution_fence {
        let proof =
            super::super::trigger_first_messages::proof_in_session(store, &command, session)
                .await
                .map_err(|_| CommandLedgerError::Conflict)?;
        fence
            .require_proof(&proof)
            .map_err(|_| CommandLedgerError::Conflict)?;
    }
    let dispatch =
        bind_command_dispatch(&mut command, &lane, current, latest_turn, mutation, &now)?;
    if let Some(fence) = &mutation.execution_fence {
        let evidence = fence
            .authorization_audit()
            .map_err(|_| CommandLedgerError::Conflict)?;
        let audit = layer2_core::sandbox::agent_io::CommandAuthorizationAudit::new(
            &command,
            layer2_core::sandbox::agent_io::CommandAuthorizationEffect::Dispatch {
                dispatch: dispatch.clone(),
            },
            vec![evidence],
        )?;
        super::audit::append(store, &audit, session).await?;
    }
    worker_apply::write(store, &command, revision, &lane, session).await?;
    Ok(Some(dispatch))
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
        _ => SandboxStoreError::Conflict,
    }
}
