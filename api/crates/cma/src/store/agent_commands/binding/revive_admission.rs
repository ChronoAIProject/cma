use super::*;

impl MongoSandboxStore {
    pub(in crate::store) async fn park_revive_trigger(
        &self,
        tx: &mut ClientSession,
        op: CommandReviveOperation<'_>,
        command: AdmittedAgentCommand,
    ) -> Result<(), ApplyError> {
        let predicate = doc! {
            "_id": op.sandbox_id.as_str(),
            "status": SandboxStatus::Reviving.as_str(),
            "op_lease.op_id": op.op_id,
            "op_lease.op_fence": signed(op.op_fence, "revive fence")
                .map_err(|_| CommandLedgerError::Corrupt)?,
            REVIVE_TRIGGER_COMMAND: {"$exists": false},
        };
        let parked = self.park_for_revive(tx, op, command, None).await?;
        let id = parked.receipt.envelope.command_id.as_str();
        let result = self
            .sandboxes
            .update_one(predicate, doc! {"$set": {REVIVE_TRIGGER_COMMAND: id}})
            .session(tx)
            .await?;
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    /// Park the command in the transaction that installs its Revive lease.
    pub async fn park_for_revive(
        &self,
        tx: &mut ClientSession,
        op: CommandReviveOperation<'_>,
        command: AdmittedAgentCommand,
        paused_after: Option<PauseAdmission<'_>>,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        if !command.awaiting_claim(&layer2_core::now_rfc3339())
            || command.work.failure.is_some()
            || command.work.observation.is_some()
        {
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
                "revive_operation": {"$exists": false},
            };
        }
        prior.extend(doc! {
            "_id": command.receipt.envelope.command_id.as_str(),
            "revision": signed(command.revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?,
            "channel_history_seal": {"$exists": false},
        });
        let row = self
            .agent_commands
            .find_one(prior.clone())
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        let mut elected = records::read(&row)?;
        if (prior.contains_key("wake_after_pause")
            && row.get("wake_after_pause") != prior.get("wake_after_pause"))
            || elected != command
            || !matches!(
                elected.receipt.envelope.command,
                AgentCommand::Message { .. }
            )
        {
            return Err(CommandLedgerError::Conflict.into());
        }
        revive_agent_status(self, &op, &elected.receipt.envelope.agent_id, tx).await?;
        elected.work.lease = None;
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
                    "record.work.lease": Bson::Null,
                }, "$unset": {"wake_after_pause": ""}},
            )
            .session(tx)
            .await?;
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(elected)
    }

    pub(in crate::store) async fn settle_revive_trigger(
        &self,
        tx: &mut ClientSession,
        op: CommandReviveOperation<'_>,
        parent: &Document,
        outcome: ReviveTriggerOutcome<'_>,
    ) -> Result<(), ApplyError> {
        let Some(id) = parent.get(REVIVE_TRIGGER_COMMAND) else {
            return Ok(());
        };
        let id = id.as_str().ok_or(CommandLedgerError::Corrupt)?;
        let status = match outcome {
            ReviveTriggerOutcome::Published(_) => SandboxStatus::Active,
            ReviveTriggerOutcome::RolledBack(_) => SandboxStatus::Paused,
        };
        let evidence = op.evidence(self, status, tx).await?;
        let mut filter = doc! {
            "_id": id,
            "status": {"$in": [records::ADMITTED, records::INTERRUPTED, "cancelled"]},
            "revive_operation": evidence,
        };
        let row = self
            .agent_commands
            .find_one(filter.clone())
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        let command = records::read(&row)?;
        // Stop and Delete settle this command and its reservation together.
        // Their receipt remains valid if the Agent has since changed custody.
        if row.get_str("status").ok() == Some(records::INTERRUPTED) {
            let receipt = row
                .get_document("interruption")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            if receipt.get_str("op_id").ok().is_none_or(str::is_empty)
                || command.status != AgentResponseStatus::Cancelled
                || command.work.lease.is_some()
                || command.work.dispatch.is_some()
            {
                return Err(CommandLedgerError::Corrupt.into());
            }
            return Ok(());
        }
        if command.status == AgentResponseStatus::Cancelled {
            return super::super::queued_cancellation::apply::validate_revive_cancellation(
                self, &command, tx,
            )
            .await;
        }
        let settlement = match outcome {
            ReviveTriggerOutcome::RolledBack(failure) => ReviveSettlement::Failed(failure.clone()),
            ReviveTriggerOutcome::Published(at) => {
                use layer2_core::sandbox::agent_io::CommandFailureCode;

                let agent_id = &command.receipt.envelope.agent_id;
                match revive_agent_status(self, &op, agent_id, tx).await? {
                    // A Starting Agent's ordinary queue is claimable after startup publishes.
                    AgentStatus::Starting | AgentStatus::Ready => ReviveSettlement::Runnable,
                    AgentStatus::Failed => ReviveSettlement::Failed(CommandFailure {
                        code: CommandFailureCode::AgentUnavailable,
                        at: at.to_owned(),
                    }),
                    _ => return Err(CommandLedgerError::StaleClaim.into()),
                }
            }
        };
        filter.insert("status", records::ADMITTED);
        self.settle_parked_revive_command(tx, row, filter, &settlement)
            .await
    }
}
