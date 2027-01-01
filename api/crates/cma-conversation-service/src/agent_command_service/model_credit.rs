use super::{
    credit_rules::{
        billable_command, final_fence, hold_refused, keeps_outer_answer, personal_command,
        reservation_route, Paid, Route, Saved,
    },
    record::{owner, same_checkpoint},
    *,
};
use layer2_core::sandbox::{
    model_credit::{AdmissionHold, AgentTurnFunding, Checkpoint, FundingError},
    task_experience::TaskExperiencePolicy,
};

pub(super) struct ModelCreditRefusal {
    funding: Option<Arc<AgentTurnFunding>>,
    pending: Option<AdmissionHold>,
}

pub(super) struct ReservationPolicy<'a> {
    pub(super) requires_funding: bool,
    pub(super) may_refresh: bool,
    pub(super) sandbox_fence: Option<u64>,
    pub(super) retained_append: Option<&'a layer2_core::sandbox::Agent>,
    /// Set for the one command admitted under a Guild launch grant.
    pub(super) guild_launch: Option<&'a layer2_core::guild_shares::launch::GuildLaunchAdmission>,
}

impl ModelCreditRefusal {
    // formal: no decision — Report the refused hold and forget it only after the answer.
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
    // formal: no decision — Hand a hold that is still open to a task of the current runtime, which reports it.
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

impl AgentCommandService {
    // formal: no decision — Copy the service with the policy.
    pub fn with_task_experience(self: Arc<Self>, policy: Arc<TaskExperiencePolicy>) -> Arc<Self> {
        Arc::new(Self {
            task_experience: policy,
            ..(*self).clone()
        })
    }

    // formal: no decision — Build an empty record of refused holds with the funding service.
    pub(super) fn model_credit_refusal(&self) -> ModelCreditRefusal {
        ModelCreditRefusal {
            funding: self.model_funding.clone(),
            pending: None,
        }
    }

    // formal: no decision — Copy the service with the money requirement.
    pub fn with_model_credit_required(self: Arc<Self>, required: bool) -> Arc<Self> {
        Arc::new(Self {
            model_credit_required: required,
            ..(*self).clone()
        })
    }

    // formal: no decision — Copy the service with the funding service.
    pub fn with_model_funding(
        self: Arc<Self>,
        funding: Option<Arc<AgentTurnFunding>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            model_funding: funding,
            ..(*self).clone()
        })
    }

    // formal: no decision — Ask the store for its support.
    pub fn supports_folded_outer_claim(&self) -> bool {
        self.store.supports_folded_outer_claim()
    }

    // formal: core — Reserve the command and, when money is required, its hold. | AgentTurnFunding and AgentCommandStore | The hold gives the command its identity, and a successor is registered before the earlier hold is settled. A hold is refused only when the store has answered, never when a commit may be hidden. A store answer that cannot repeat settles the hold at once. Also decided by agent_command_service::credit_rules::keeps_outer_answer, agent_command_service::admission_rules::repeats_admission, agent_command_service::credit_rules::final_fence. | agent_command_service::credit_rules::reservation_route
    pub(super) async fn reserve_with_model_credit(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        mut request: CommandReservation,
        policy: ReservationPolicy<'_>,
        deferred_refusal: &mut ModelCreditRefusal,
    ) -> Result<Result<CommandReservationResult, CommandLedgerError>, CommandAdmissionError> {
        let capability = command_capability(&request.envelope.command);
        let funding = policy
            .requires_funding
            .then(|| {
                self.model_funding
                    .as_ref()
                    .ok_or(AgentOperationError::ModelFundingUnsupported)
            })
            .transpose()?;
        let mut refusal = self.model_credit_refusal();
        if let Some(funding) = funding {
            self.reserve_model_credit(funding, authorized, &request, &mut refusal)
                .await?;
            let held = refusal
                .pending
                .as_ref()
                .ok_or(CommandLedgerError::Corrupt)?;
            if let Some(previous) = deferred_refusal.pending.as_ref() {
                // Register the successor before retiring the known-aborted
                // participant so the same reservation stays funded throughout.
                if !same_checkpoint(&held.checkpoint, &previous.checkpoint) {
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
        let key_sha256 = request.key_sha256.clone();
        let result = self
            .with_authority_bound(authorized, capability, async {
                // During the store call a dropped future may hide a commit.
                let in_flight = refusal.pending.take();
                let route = reservation_route(
                    policy.guild_launch.is_some(),
                    policy.sandbox_fence,
                    policy.retained_append.is_some(),
                );
                let result = match (route, policy.guild_launch, policy.retained_append) {
                    (Route::Launch, Some(admission), _) => {
                        self.store.reserve_guild_launch(request, admission).await
                    }
                    (Route::Fenced(fence), ..) => {
                        self.store
                            .reserve_command_at_sandbox_fence(request, fence)
                            .await
                    }
                    (Route::Append, _, Some(observed)) => {
                        self.store.reserve_retained_append(request, observed).await
                    }
                    _ => self.store.reserve_command(request).await,
                };
                refusal.pending =
                    in_flight.filter(|held| admission_refused(&result, &held.checkpoint));
                result
            })
            .await;
        let end = result.as_ref().ok().map(store_end);
        if !keeps_outer_answer(end) {
            clear_current_outer_completion_sealed();
        }
        if current_outer_completion_needs_fallback(&key_sha256) {
            refusal.settle().await?;
            return Err(CommandLedgerError::Conflict.into());
        }
        if end.is_some_and(|end| repeats_admission(end, policy.may_refresh)) {
            deferred_refusal.pending = refusal.pending.take();
        } else {
            refusal.settle().await?;
        }
        // An unavailable write or a failed authorization response may hide a commit.
        // Keep the exact hold so a worker can settle it from the durable receipt.
        // Fresh personal-owner commands under a static-response outer completion
        // return no private state and were already fenced inside the snapshot tx.
        if final_fence(
            policy.requires_funding,
            end,
            current_outer_operation_completion(&key_sha256).is_some(),
            is_personal_owner_direct(authorized, target, capability),
        ) {
            self.fence(authorized, target, capability).await?;
        }
        result
    }

    // formal: no decision — Reserve the hold within the authority and keep it even when the authority ends.
    async fn reserve_model_credit(
        &self,
        funding: &AgentTurnFunding,
        authorized: &AuthorizedResource,
        request: &CommandReservation,
        refusal: &mut ModelCreditRefusal,
    ) -> Result<(), CommandAdmissionError> {
        let lineage = &authorized.snapshot.lineage;
        let agent = lineage.agent.as_ref().ok_or(CommandLedgerError::Corrupt)?;
        self.with_authority_bound(
            authorized,
            command_capability(&request.envelope.command),
            async {
                // Keep confirmed custody even if the outer authorization fence
                // expires as this funding request returns.
                refusal.pending = Some(
                    funding
                        .reserve_admission(request, agent, &lineage.sandbox)
                        .await?,
                );
                Ok::<(), FundingError>(())
            },
        )
        .await?
        .map_err(|error| AgentOperationError::from(error).into())
    }

    // formal: no decision — Ask the money requirement of Layer 2 with the configured value.
    pub(super) fn require_unfunded_admission(&self) -> Result<(), AgentOperationError> {
        layer2_core::sandbox::model_credit::require_available(self.model_credit_required)
    }

    // formal: core — Ask for money only for a command that can use the model. | In-memory command | Read the kind of the command. | agent_command_service::credit_rules::billable_command
    pub(super) fn require_model_credit(
        &self,
        command: &AgentCommand,
    ) -> Result<(), AgentOperationError> {
        if billable_command(work(command)) {
            self.require_unfunded_admission()
        } else {
            Ok(())
        }
    }
}

// formal: no decision — Report one refused hold within the bound.
async fn report_refusal(
    funding: &AgentTurnFunding,
    held: &AdmissionHold,
) -> Result<(), CommandAdmissionError> {
    bounded(funding.refuse_admission(held))
        .await?
        .map_err(|error| AgentOperationError::from(error).into())
}

// formal: core — Say whether the command belongs to the person who sent it. | Access decision of cma-access | Read the binding, the deadline, the capability, the scope and the caller. | agent_command_service::credit_rules::personal_command
fn is_personal_owner_direct(
    authorized: &AuthorizedResource,
    target: &ResourceTarget,
    capability: ResourceCapability,
) -> bool {
    let scope = authorized.snapshot.scope(target).ok();
    personal_command(
        authorized.binding_authority().is_some(),
        authorized
            .decision
            .revalidation_deadline(capability)
            .is_some(),
        authorized.decision.require(capability).is_ok(),
        scope.as_ref().map(|scope| owner(&scope.owner)),
        authorized.caller().subject.as_str(),
    )
}

// formal: core — Say whether the answer of the store proves that the hold was not used. | Money checkpoint of Layer 2 | Read both identities of the hold and of the stored command. | agent_command_service::credit_rules::hold_refused
fn admission_refused(
    result: &Result<CommandReservationResult, CommandLedgerError>,
    held: &Checkpoint,
) -> bool {
    let paid = held.reservation.command.as_ref().map(|identity| Paid {
        command: identity.command_id.as_str(),
        response: identity.response_id.as_str(),
    });
    let saved = match result {
        Ok(
            CommandReservationResult::Existing(record) | CommandReservationResult::Created(record),
        ) => Some(Saved {
            command: record.receipt.envelope.command_id.as_str(),
            response: record.receipt.response_id.as_ref().map(|id| id.as_str()),
        }),
        Err(_) => None,
    };
    hold_refused(store_end(result), paid, saved)
}
