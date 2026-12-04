use super::super::sandbox_mongo::{
    abort_with_acknowledgment, commit_transaction, is_confirmed_body_retry, is_duplicate_key,
    start_transaction, CommitOutcome,
};
use super::{
    reserve, retry, ApplyError, CommandLedgerError, CommandReservation, CommandReservationResult,
    FundingAdmissionAttempt, MongoSandboxStore,
};
use crate::store::transaction_terminal::GuardedTerminal as _;

impl MongoSandboxStore {
    pub(super) async fn reserve_command_with_attempt(
        &self,
        request: CommandReservation,
        attempt: Option<&FundingAdmissionAttempt>,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_command");
        let result = async {
            request.require_non_channel()?;
            request.validate()?;
            if self
                .fleet_log_activation
                .selected(&request.envelope.agent_id)
                && matches!(
                    request.envelope.command,
                    layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
                )
            {
                request.require_current_authority()?;
                self.prepare_fleet_log(&request.envelope.agent_id).await;
            }
            // Local period-row writers are scheduled for the whole retry loop
            // (concurrency rule 5); the guard drops with this block, before
            // the admission telemetry below is recorded.
            let _platform = match request.envelope.command {
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. } => {
                    self.platform_write_guard().await
                }
                _ => None,
            };
            let mut retries = retry::CommandAdmissionRetries::new(request.authority_deadline);
            let mut transient_abort = false;
            while retries.next().await {
                request.require_current_authority()?;
                let mut session = self
                    .client
                    .start_session()
                    .await
                    .map_err(|_| CommandLedgerError::Unavailable)?;
                start_transaction(&mut session)
                    .await
                    .map_err(|_| CommandLedgerError::Unavailable)?;
                let result = match reserve::apply_with_funding(self, &request, attempt, &mut session).await {
                    Ok(result) => result,
                    Err(ApplyError::Domain(error)) => {
                        if error == CommandLedgerError::Conflict
                            && request.binding.is_none()
                            && request.envelope.continuation.is_none()
                        {
                            abort_with_acknowledgment(&mut session)
                                .await
                                .map_err(|_| CommandLedgerError::Unavailable)?;
                            tracing::info!(agent_hash = %request.admission_agent_hash(),
                                transaction_disposition = "precommit_abort_acknowledged",
                                "Command admission transaction refused");
                            return Err(CommandLedgerError::KnownAborted);
                        }
                        let _ = session.abort_guarded().await;
                        return Err(error);
                    }
                    Err(ApplyError::Driver(error)) => {
                        let _ = session.abort_guarded().await;
                        if is_confirmed_body_retry(&error) {
                            if is_duplicate_key(&error)
                                && self.response_identity_conflicts(&request).await?
                            {
                                tracing::info!(agent_hash = %request.admission_agent_hash(),
                                    condition = "response_id_exists",
                                    "Command admission identity refused");
                                return Err(CommandLedgerError::Conflict);
                            }
                            transient_abort = true;
                            tracing::info!(agent_hash = %request.admission_agent_hash(),
                                driver_code = crate::store::member_write_diagnostics::driver_code(&error),
                                transaction_disposition = "body_retry",
                                "Command admission transaction refused");
                            continue;
                        }
                        return Err(CommandLedgerError::Unavailable);
                    }
                };
                if let Err(error) = request.require_current_authority() {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(result),
                    CommitOutcome::Retry(error) => {
                        transient_abort = true;
                        tracing::info!(agent_hash = %request.admission_agent_hash(),
                            driver_code = crate::store::member_write_diagnostics::driver_code(&error),
                            transaction_disposition = "commit_retry",
                            "Command admission transaction refused");
                        continue;
                    }
                    // Nothing has executed. Never acknowledge an unconfirmed
                    // reservation or discard its permanent idempotency identity.
                    outcome @ (CommitOutcome::Unknown(_) | CommitOutcome::Failed(_)) => {
                        tracing::info!(agent_hash = %request.admission_agent_hash(),
                            transaction_disposition = if matches!(outcome, CommitOutcome::Unknown(_)) {
                                "commit_unknown"
                            } else {
                                "commit_failed"
                            },
                            "Command admission transaction refused");
                        return Err(CommandLedgerError::Unavailable);
                    }
                }
            }
            Err(if transient_abort
                && request.binding.is_none()
                && request.envelope.continuation.is_none()
                && matches!(request.envelope.command, layer2_core::sandbox::agent_io::AgentCommand::Message { .. })
            {
                CommandLedgerError::Unavailable
            } else {
                CommandLedgerError::Conflict
            })
        }
        .await;
        observation.reservation(&result);
        if matches!(&result, Ok(CommandReservationResult::Created(_))) {
            self.notify_agent_command_admitted();
        }
        result
    }
}
