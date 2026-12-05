use super::*;
use crate::sandbox::{
    model_credit::{AdmissionHold, AgentTurnFunding, Checkpoint, FundingError},
    task_experience::TaskExperiencePolicy,
    AgentApprovalDecision,
};

pub(super) struct ModelCreditRefusal {
    funding: Option<Arc<AgentTurnFunding>>,
    pending: Option<AdmissionHold>,
}

impl ModelCreditRefusal {
    pub(super) async fn settle(&mut self) -> Result<(), CommandAdmissionError> {
        if let Some(held) = &self.pending {
            let funding = self.funding.as_ref().ok_or(CommandLedgerError::Corrupt)?;
            report_refusal(funding, held).await?;
            self.pending = None;
        }
        Ok(())
    }
}

impl Drop for ModelCreditRefusal {
    fn drop(&mut self) {
        let (Some(funding), Some(held)) = (self.funding.take(), self.pending.take()) else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if report_refusal(&funding, &held).await.is_err() {
                    tracing::warn!(
                        "Could not settle a definitively refused model credit participant"
                    );
                }
            });
        }
    }
}

#[path = "funding_attempt_guard.rs"]
mod guard;
use guard::FundingAttemptGuard;

pub(super) enum FundingAdmission {
    Proceed(Option<Box<FundingAttemptGuard>>),
    Admitted(Box<CommandStatusView>),
}

impl AgentCommandService {
    pub fn with_task_experience(self: Arc<Self>, policy: Arc<TaskExperiencePolicy>) -> Arc<Self> {
        Arc::new(Self {
            task_experience: policy,
            ..(*self).clone()
        })
    }

    pub(super) fn model_credit_refusal(&self) -> ModelCreditRefusal {
        ModelCreditRefusal {
            funding: self.model_funding.clone(),
            pending: None,
        }
    }

    pub fn with_model_credit_required(self: Arc<Self>, required: bool) -> Arc<Self> {
        Arc::new(Self {
            model_credit_required: required,
            ..(*self).clone()
        })
    }

    pub fn with_model_funding(
        self: Arc<Self>,
        funding: Option<Arc<AgentTurnFunding>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            model_funding: funding,
            ..(*self).clone()
        })
    }

    pub(super) async fn exact_funding_replay(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        request: &CommandReservation,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let record = self
            .with_authority_bound(
                authorized,
                command_capability(&request.envelope.command),
                self.store
                    .get_admitted_command(&request.scope(), &request.key_sha256),
            )
            .await;
        self.fence(
            authorized,
            target,
            command_capability(&request.envelope.command),
        )
        .await?;
        request.require_current_authority()?;
        record??.map(|record| receipt(request, record)).transpose()
    }

    pub(super) async fn funding_admission(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        request: &CommandReservation,
        required: bool,
    ) -> Result<FundingAdmission, CommandAdmissionError> {
        if !required {
            return Ok(FundingAdmission::Proceed(None));
        }
        if self.model_funding.is_none() {
            return Err(AgentOperationError::ModelFundingUnsupported.into());
        }
        let capability = command_capability(&request.envelope.command);
        let decision = self
            .with_authority_bound(
                authorized,
                capability,
                self.store.begin_funding_admission(request),
            )
            .await;
        let decision = decision
            .and_then(|result| result.map_err(Into::into))
            .and_then(|decision| match decision {
                BeginFundingAdmission::Started(attempt) => {
                    Ok(FundingAdmission::Proceed(Some(Box::new(
                        FundingAttemptGuard::new(self.store.clone(), request.clone(), attempt),
                    ))))
                }
                BeginFundingAdmission::Existing(record) => Ok(FundingAdmission::Admitted(
                    Box::new(receipt(request, *record)?),
                )),
                BeginFundingAdmission::Refused(refusal) => {
                    Err(CommandAdmissionError::FundingRefused(refusal))
                }
                BeginFundingAdmission::Pending => Err(unconfirmed_funding()),
            });
        self.fence(authorized, target, capability).await?;
        request.require_current_authority()?;
        decision
    }

    pub(super) async fn complete_funding_attempt(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        request: &CommandReservation,
        attempt: Option<Box<FundingAttemptGuard>>,
        result: Result<CommandStatusView, CommandAdmissionError>,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        if let Some(mut attempt) = attempt {
            let can_fence = result.is_err()
                && !matches!(&result, Err(CommandAdmissionError::FundingRefused(_)));
            if can_fence {
                // Winning durable admission takes precedence even after a lost write reply.
                if let Some(receipt) = self
                    .exact_funding_replay(authorized, target, request)
                    .await?
                {
                    attempt.disarm();
                    return Ok(receipt);
                }
                // Fence the finished writer while retaining any uncertain hold.
                // The successor must reconcile the original phase before reserving.
                self.with_authority_bound(
                    authorized,
                    command_capability(&request.envelope.command),
                    self.store.recover_funding_admission(request, &attempt),
                )
                .await??;
            }
            attempt.disarm();
        }
        result
    }

    pub(super) async fn reserve_with_model_credit(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        mut request: CommandReservation,
        attempt: Option<&FundingAttemptGuard>,
        may_refresh: bool,
        deferred_refusal: &mut ModelCreditRefusal,
    ) -> Result<Result<CommandReservationResult, CommandLedgerError>, CommandAdmissionError> {
        let capability = command_capability(&request.envelope.command);
        let mut refusal = self.model_credit_refusal();
        if let Some(attempt) = attempt {
            attempt.restore_identity(&mut request);
            self.reserve_model_credit(
                authorized,
                target,
                &request,
                attempt,
                deferred_refusal.pending.is_some(),
                &mut refusal,
            )
            .await?;
            let held = refusal
                .pending
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?;
            if let Some(previous) = deferred_refusal.pending.as_ref() {
                // Register the successor before retiring the known-aborted
                // participant so the same reservation stays funded throughout.
                if held.checkpoint != previous.checkpoint {
                    refusal.settle().await?;
                    return Err(CommandLedgerError::Conflict.into());
                }
                if let Err(error) = deferred_refusal.settle().await {
                    refusal.settle().await?;
                    return Err(error);
                }
            }
            let identity = held
                .checkpoint
                .reservation
                .command
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?;
            let command_ref = identity.command_id.to_string();
            request.envelope.command_id = identity.command_id.clone();
            request.envelope.source.reference = command_ref.clone();
            request.envelope.correlation_id = command_ref;
            request.response_id = Some(identity.response_id.clone());
            if let Err(error) = self.fence(authorized, target, capability).await {
                refusal.settle().await?;
                return Err(error);
            }
        }
        let result = self
            .with_authority_bound(authorized, capability, async {
                // During the store call a dropped future may hide a commit.
                let in_flight = refusal.pending.take();
                let result = match attempt {
                    Some(attempt) => self.store.reserve_funded_command(request, attempt).await,
                    None => self.store.reserve_command(request).await,
                };
                refusal.pending =
                    in_flight.filter(|held| admission_refused(&result, &held.checkpoint));
                result
            })
            .await;
        if may_refresh && matches!(&result, Ok(Err(CommandLedgerError::KnownAborted))) {
            deferred_refusal.pending = refusal.pending.take();
        } else {
            refusal.settle().await?;
        }
        // An unavailable write or a failed authorization response may hide a commit.
        // Keep the exact hold so a worker can settle it from the durable receipt.
        self.fence(authorized, target, capability).await?;
        result
    }

    async fn reserve_model_credit(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        request: &CommandReservation,
        attempt: &FundingAdmissionAttempt,
        previous_hold: bool,
        refusal: &mut ModelCreditRefusal,
    ) -> Result<(), CommandAdmissionError> {
        let capability = command_capability(&request.envelope.command);
        let lineage = &authorized.snapshot.lineage;
        let agent = lineage.agent.as_ref().ok_or(CommandLedgerError::Corrupt)?;
        let funding = self
            .model_funding
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let proof_available = !previous_hold && !attempt.replaying_hold();
        let operation = async {
            let preparation = tokio::time::timeout(
                FUNDING_IO_BOUND,
                funding.prepare_admission(request, agent, &lineage.sandbox),
            )
            .await
            .unwrap_or(Err(FundingError::Unavailable));
            let reservation = match preparation {
                Ok(reservation) => reservation,
                // Only an explicit reservation decision can prove insufficient credits.
                Err(FundingError::Unavailable | FundingError::Insufficient) if !proof_available => {
                    return Err(FundingCheck::Unconfirmed(
                        FundingError::ReconciliationRequired,
                    ));
                }
                Err(FundingError::Unavailable | FundingError::Insufficient) => {
                    return Err(FundingCheck::Refused(FundingRefusalReason::Unavailable));
                }
                Err(FundingError::Unsupported) if proof_available => {
                    return Err(FundingCheck::Refused(FundingRefusalReason::Unsupported));
                }
                Err(error) => return Err(FundingCheck::Unconfirmed(error)),
            };
            let reserve = async {
                if attempt.replaying_hold() {
                    funding.reconcile_admission(&reservation).await?;
                }
                funding.reserve_admission(reservation).await
            };
            match tokio::time::timeout(FUNDING_IO_BOUND, reserve).await {
                Ok(Ok(hold)) => {
                    refusal.pending = Some(hold);
                    Ok(())
                }
                Ok(Err(FundingError::Insufficient)) if proof_available => {
                    Err(FundingCheck::Refused(FundingRefusalReason::Insufficient))
                }
                Err(_) | Ok(Err(FundingError::Unavailable | FundingError::Insufficient)) => Err(
                    FundingCheck::Unconfirmed(FundingError::ReconciliationRequired),
                ),
                Ok(Err(error)) => Err(FundingCheck::Unconfirmed(error)),
            }
        };
        let result = self
            .with_authority_bound(authorized, capability, operation)
            .await?;
        let reason = match result {
            Ok(()) => return Ok(()),
            Err(FundingCheck::Unconfirmed(uncertain)) => {
                return Err(AgentOperationError::from(uncertain).into())
            }
            Err(FundingCheck::Refused(reason)) => reason,
        };
        self.fence(authorized, target, capability).await?;
        request.require_current_authority()?;
        let refused = self
            .with_authority_bound(
                authorized,
                capability,
                self.store
                    .refuse_funding_admission(request, attempt, reason),
            )
            .await;
        self.fence(authorized, target, capability).await?;
        request.require_current_authority()?;
        let proof = refused??.refusal().ok_or(CommandLedgerError::Corrupt)?;
        tracing::info!(reason = ?proof.reason(), attempt = proof.attempt_revision(),
            agent_hash = %request.admission_agent_hash(), "Model funding refused command admission");
        Err(CommandAdmissionError::FundingRefused(proof))
    }

    pub(in crate::sandbox::agent_io) fn require_model_credit(
        &self,
        command: &AgentCommand,
    ) -> Result<(), AgentOperationError> {
        let potentially_billable = matches!(
            command,
            AgentCommand::Message { .. }
                | AgentCommand::Steer { .. }
                | AgentCommand::AnswerApproval {
                    decision: AgentApprovalDecision::Allow | AgentApprovalDecision::Deny,
                    ..
                }
        );
        crate::sandbox::model_credit::require_available(
            self.model_credit_required && potentially_billable,
        )
    }
}

enum FundingCheck {
    Refused(FundingRefusalReason),
    Unconfirmed(FundingError),
}

const FUNDING_IO_BOUND: Duration = Duration::from_secs(5);

fn receipt(
    request: &CommandReservation,
    record: AdmittedAgentCommand,
) -> Result<CommandStatusView, CommandAdmissionError> {
    let CommandReservationResult::Existing(record) = request.replay(record)? else {
        return Err(CommandLedgerError::Corrupt.into());
    };
    Ok(CommandStatusView::from_record(&record))
}

fn unconfirmed_funding() -> CommandAdmissionError {
    AgentOperationError::from(FundingError::ReconciliationRequired).into()
}

async fn report_refusal(
    funding: &AgentTurnFunding,
    held: &AdmissionHold,
) -> Result<(), CommandAdmissionError> {
    bounded(funding.refuse_admission(held))
        .await?
        .map_err(|error| AgentOperationError::from(error).into())
}

fn admission_refused(
    result: &Result<CommandReservationResult, CommandLedgerError>,
    held: &Checkpoint,
) -> bool {
    match result {
        Ok(CommandReservationResult::Existing(record)) => {
            !held.reservation.command.as_ref().is_some_and(|identity| {
                identity.command_id == record.receipt.envelope.command_id
                    && Some(&identity.response_id) == record.receipt.response_id.as_ref()
            })
        }
        Ok(CommandReservationResult::Created(_))
        | Err(
            CommandLedgerError::Corrupt
            | CommandLedgerError::Unavailable
            | CommandLedgerError::ControlBusy,
        ) => false,
        Err(
            CommandLedgerError::Budget(_)
            | CommandLedgerError::OwnerBudgetExhausted { .. }
            | CommandLedgerError::AdmissionPaused
            | CommandLedgerError::SessionCapacityUnavailable
            | CommandLedgerError::Invalid
            | CommandLedgerError::NotFound
            | CommandLedgerError::IdempotencyConflict
            | CommandLedgerError::Conflict
            | CommandLedgerError::KnownAborted
            | CommandLedgerError::StaleClaim
            | CommandLedgerError::NotAdmissible
            | CommandLedgerError::QueueFull,
        ) => true,
    }
}
