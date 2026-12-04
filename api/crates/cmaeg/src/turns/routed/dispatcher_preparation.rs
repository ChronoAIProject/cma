//! Pending-target preparation and the Activity reason it leaves on failure.
use super::*;
use tracing::Instrument;

impl Dispatcher {
    /// A retained checkpoint is the only retry authority. Never re-inspect
    /// after marker acknowledgement, including an ambiguous reservation reply.
    pub(super) async fn prepare_binding(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        acknowledgement_at: Option<tokio::time::Instant>,
    ) -> Result<Option<u64>, ExecutionError> {
        const BUDGET: std::time::Duration = std::time::Duration::from_secs(20);
        if lease.state.binding_preparation.is_none() {
            let current = self.current(plan, target).await?;
            self.journal.renew(lease).await?;
            self.journal.guard(lease).await?;
            let inspect = async {
                tokio::time::timeout(BUDGET, async {
                    use super::super::generation_provenance::GenerationProvenance;
                    match self
                        .journal
                        .inherited_binding_generation(&self.plans, plan, target)
                        .await?
                    {
                        GenerationProvenance::Fresh => {
                            self.port.inspect_binding(plan, target, &current).await
                        }
                        GenerationProvenance::Inherited {
                            original_admission_id,
                            original_target_id,
                            generation,
                        } => Ok(BindingPreparation::Inherited {
                            version: 1,
                            binding_id: target.launch.provider.binding_id.to_string(),
                            original_admission_id,
                            original_target_id,
                            generation,
                        }),
                    }
                })
                .await
                .map_err(|_| ExecutionError::Unavailable)?
            };
            let observed = self
                .wait_for_preparation(plan, target, lease, &current, acknowledgement_at, inspect)
                .await?;
            self.journal
                .pin_binding_preparation(lease, plan, target, observed)
                .await?;
        }
        if let Some(BindingPreparation::Pending { intent }) =
            lease.state.binding_preparation.clone()
        {
            // Any revocation, routing edit or credential rotation prevents the
            // mutation even when the original plan/marker remains durable.
            let current = self.current(plan, target).await?;
            self.journal.renew(lease).await?;
            self.journal.guard(lease).await?;
            if lease.state.event_expires_at <= (self.journal.clock)() {
                return Err(ExecutionError::Expired);
            }
            let reserve = async {
                tokio::time::timeout(BUDGET, self.port.reserve_binding(target, &current, &intent))
                    .await
                    .map_err(|_| ExecutionError::Unavailable)?
            };
            let receipt = self
                .wait_for_preparation(plan, target, lease, &current, acknowledgement_at, reserve)
                .await?;
            self.journal
                .record_binding_preparation(lease, plan, target, receipt)
                .await?;
        }
        lease
            .state
            .binding_preparation
            .as_ref()
            .ok_or(ExecutionError::Corrupt)?
            .resolved_generation()
    }

    pub(super) async fn prepare_pending(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        current: Arc<ResolvedChannel>,
        acknowledgement_at: Option<tokio::time::Instant>,
    ) -> Result<FrozenTurn, ExecutionError> {
        let body = self
            .prepare_body(plan, target, lease, current, acknowledgement_at)
            .await?;
        self.journal.freeze(lease, plan, target, &body).await
    }

    /// Prepare the binding, conversation and frozen body of a pending target.
    async fn prepare_body(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        current: Arc<ResolvedChannel>,
        acknowledgement_at: Option<tokio::time::Instant>,
    ) -> Result<FrozenTurn, ExecutionError> {
        let generation = if plan.prepares_binding(target) {
            self.prepare_binding(plan, target, lease, acknowledgement_at)
                .await?
        } else {
            None
        };
        let current = if plan.prepares_binding(target) {
            let current = self.current(plan, target).await?;
            self.journal.renew(lease).await?;
            self.journal.guard(lease).await?;
            current
        } else {
            current
        };
        let span = tracing::debug_span!(
            "routed_prepare",
            event_sha256 = %super::super::storage::hash(plan.identity.event_id.as_str().as_bytes()),
            target_sha256 = %super::super::storage::hash(target.id.as_bytes()),
        );
        let prepare = self
            .port
            .prepare_at_generation(plan, target, &current, generation)
            .instrument(span);
        let body = self
            .wait_for_preparation(plan, target, lease, &current, acknowledgement_at, prepare)
            .await?;
        validate_delivery(&body, &current, target)?;
        Ok(body)
    }

    /// A target that cannot be prepared stays queued; name why on its activity
    /// so the owner sees more than an unexplained queue. Only this worker's own
    /// failures are named: a lost lease belongs to the worker that took over.
    pub(super) async fn observe_preparation_failure(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        error: &ExecutionError,
    ) {
        let Some(code) = preparation_failure_code(error) else {
            return;
        };
        let mut change = crate::activity::Change::state(
            target.launch.consumer.as_str(),
            crate::activity::ConsumerState::Queued,
            None,
        );
        change.last_non_admission_code = Some(code.into());
        self.journal.observe(&plan.identity, change).await;
    }
}

/// The closed activity code naming why a target could not be prepared.
pub(in crate::turns::routed) fn preparation_failure_code(
    error: &ExecutionError,
) -> Option<&'static str> {
    Some(match error {
        ExecutionError::LostLease => return None,
        ExecutionError::Busy => "preparation_provider_busy",
        ExecutionError::Unavailable => "preparation_provider_unavailable",
        ExecutionError::Uncertain => "preparation_outcome_uncertain",
        ExecutionError::AuthorityChanged => "preparation_authority_changed",
        ExecutionError::Expired => "preparation_event_expired",
        ExecutionError::Unsupported => "preparation_unsupported",
        ExecutionError::Invalid
        | ExecutionError::Corrupt
        | ExecutionError::IdempotencyConflict
        | ExecutionError::OperationLimit
        | ExecutionError::Abandoned => "preparation_failed",
    })
}

pub(super) fn validate_delivery(
    body: &FrozenTurn,
    current: &ResolvedChannel,
    target: &StoredTarget,
) -> Result<(), ExecutionError> {
    if matches!(
        target.launch.event.reply,
        cmaeg_core::seal::ReplyAddress::NativeLark(_)
    ) && crate::native_lark::credentials(&current.definition, &target.launch.event.reply)
        .is_none()
    {
        return Err(ExecutionError::AuthorityChanged);
    }
    let consumer = current
        .definition
        .consumer(Some(&target.launch.consumer))
        .ok_or(ExecutionError::AuthorityChanged)?;
    if body.delivery.consumer != *consumer.id
        || body.delivery.label != consumer.label
        || body.delivery.auto_final != consumer.reply.auto_final
        || body.delivery.destination != consumer.reply.destination
        || body.delivery.policy != current.definition.reply
    {
        return Err(ExecutionError::Invalid);
    }
    Ok(())
}

impl Dispatcher {
    pub(super) async fn prepare_fenced(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        current: Arc<ResolvedChannel>,
        acknowledgement_at: Option<tokio::time::Instant>,
        ticket: &mut cmaeg_execution::turns::sequencer::Ticket,
    ) -> Result<Option<PreparedInput>, ExecutionError> {
        let fenced = ticket.waits();
        if lease.state.phase == Phase::Pending
            && !fenced
            && !plan.prepares_binding(target)
            && !crate::turns::preparation::has_attachments(&plan.activity)
        {
            ticket.wait(self.journal.start_fence.bound).await;
            let body = self
                .prepare_body(plan, target, lease, current, acknowledgement_at)
                .await?;
            let staged = self.journal.stage_body(lease, plan, target, &body).await?;
            return Ok(Some(PreparedInput::Staged(staged)));
        }
        let wait = ticket.wait(self.journal.start_fence.bound);
        tokio::pin!(wait);
        let (body, waited) = {
            let prepare = async {
                if lease.state.phase == Phase::Pending {
                    self.prepare_pending(plan, target, lease, current, acknowledgement_at)
                        .await
                        .map(|body| Some(PreparedInput::Frozen(Box::new(body))))
                } else {
                    Ok(None)
                }
            };
            tokio::pin!(prepare);
            tokio::select! {
                biased;
                _ = &mut wait => (prepare.await?, true),
                result = &mut prepare => (result?, false),
            }
        };
        if !waited {
            super::super::observability_fence::remaining(&self.journal, lease, wait).await?;
        }
        if fenced {
            self.current(plan, target).await?;
            self.journal.guard(lease).await?;
            if lease.state.event_expires_at <= (self.journal.clock)() {
                return Err(ExecutionError::Expired);
            }
        }
        Ok(body)
    }
}
