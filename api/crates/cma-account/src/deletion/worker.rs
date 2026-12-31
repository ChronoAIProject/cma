//! Drive due account erasures through `ERASURE_ORDER`, one fenced step per claim.
//!
//! The store's lease is the only authority: a worker claims a due erasure,
//! renews the lease while one step's effects run, and commits the step's
//! outcome under the claimed fence and token. A replica that loses the lease
//! abandons the step and writes nothing; its effects are idempotent and the
//! next claim repeats them.
use super::*;
use crate::worker_policy::{
    plan_final_scan, plan_renewal, plan_step_effect, plan_worker_commit, plan_worker_publication,
    residue_class_names, worker_renewal_error, worker_store_error, EffectPlan, EffectResult,
    FinalScan, RenewalPlan, WorkerCommit, WorkerPublication,
};
use std::{
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime},
};

/// What one claim did.
#[derive(Debug, PartialEq, Eq)]
pub enum ErasureTick {
    /// No erasure was due.
    Idle,
    /// One step's outcome was committed for this erasure.
    Committed(AccountDeletionId),
    /// The lease was lost; nothing was committed.
    Lost(AccountDeletionId),
}

pub struct AccountErasureWorker {
    store: Arc<dyn AccountDeletionStore>,
    effects: Arc<dyn AccountErasureEffects>,
    holder: String,
    lease: Duration,
    tombstone_retention: Duration,
}

impl AccountErasureWorker {
    // formal: no decision — Store the supplied ports, holder and durations.
    pub fn new(
        store: Arc<dyn AccountDeletionStore>,
        effects: Arc<dyn AccountErasureEffects>,
        holder: impl Into<String>,
        lease: Duration,
        tombstone_retention: Duration,
    ) -> Self {
        Self {
            store,
            effects,
            holder: holder.into(),
            lease,
            tombstone_retention,
        }
    }

    /// Claim one due erasure and commit the outcome of its current step.
    // formal: blocked — The async store and effect ports supply the observations to the worker commit and publication plans. | worker_publication_requires_exact_commit_and_completion
    pub async fn tick(&self) -> Result<ErasureTick, AccountDeletionError> {
        let now = crate::now_rfc3339();
        let Some(mut deletion) = self.store.claim_due(&self.holder, &now, self.lease).await? else {
            return Ok(ErasureTick::Idle);
        };
        let id = deletion.id.clone();
        let lease = deletion
            .work
            .lease
            .clone()
            .ok_or(AccountDeletionError::Invalid)?;
        let step = deletion.step;
        let snapshot = deletion.clone();
        let effect = self.effects.run(&snapshot, step);
        let Some(outcome) = self.renewing(&mut deletion, &lease, effect).await? else {
            return Ok(ErasureTick::Lost(id));
        };
        let expected = deletion.revision;
        let (events, checkpoint) = match self.apply(&mut deletion, lease.fence, step, outcome) {
            Ok(applied) => applied,
            Err(AccountDeletionError::StaleFence) => return Ok(ErasureTick::Lost(id)),
            Err(error) => return Err(error),
        };
        let intended = deletion.clone();
        let progress = checkpoint.clone();
        let outcome = self
            .store
            .commit(deletion, events, expected, Some(&lease.token), checkpoint)
            .await
            .map_err(worker_store_error);
        let committed = match plan_worker_commit(outcome) {
            WorkerCommit::Confirmed => true,
            WorkerCommit::Lost => false,
            WorkerCommit::ReadBack => self.store.committed(&intended, progress.as_ref()).await?,
            WorkerCommit::Refused(error) => return Err(error),
        };
        match plan_worker_publication(
            id,
            committed,
            intended.status == AccountDeletionStatus::Completed,
        ) {
            WorkerPublication::Lost(id) => Ok(ErasureTick::Lost(id)),
            WorkerPublication::Acknowledge(id) => Ok(ErasureTick::Committed(id)),
            WorkerPublication::PublishCompletionThenAcknowledge(id) => {
                self.effects.completed(&intended).await;
                Ok(ErasureTick::Committed(id))
            }
        }
    }

    /// Run claims until `shutdown` resolves, idling `poll` between empty claims.
    pub async fn run(&self, poll: Duration, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        loop {
            let outcome = tokio::select! {
                biased;
                () = &mut shutdown => return,
                outcome = self.tick() => outcome,
            };
            let idle = match outcome {
                Ok(ErasureTick::Idle) => true,
                Ok(ErasureTick::Committed(_) | ErasureTick::Lost(_)) => false,
                Err(error) => {
                    tracing::warn!(parent: None, %error, "account erasure claim failed");
                    true
                }
            };
            let pause = if idle { poll } else { Duration::ZERO };
            tokio::select! {
                biased;
                () = &mut shutdown => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Await `effect` while renewing the claimed lease every third of its
    /// duration. `None`: the lease was lost and the effect was abandoned.
    // formal: blocked — Tokio selects the effect or renewal timer. The typed renewal error and renewal plan decide whether to abandon the claim. | worker_renewal_classifies_store_conflict_without_accepting_it
    async fn renewing<F>(
        &self,
        deletion: &mut AccountDeletion,
        lease: &ErasureLease,
        effect: F,
    ) -> Result<Option<Result<StepOutcome, ErasureFailure>>, AccountDeletionError>
    where
        F: Future<Output = Result<StepOutcome, ErasureFailure>>,
    {
        tokio::pin!(effect);
        let period = (self.lease / 3).max(Duration::from_millis(100));
        loop {
            tokio::select! {
                biased;
                outcome = &mut effect => return Ok(Some(outcome)),
                () = tokio::time::sleep(period) => {
                    let expected = deletion.revision;
                    let mut renewed = deletion.clone();
                    let planned = renewed
                        .renew(lease.fence, &crate::now_rfc3339(), self.lease)
                        .map_err(worker_renewal_error);
                    match plan_renewal(false, planned) {
                        RenewalPlan::Continue(()) => {}
                        RenewalPlan::Lost => return Ok(None),
                        RenewalPlan::Refused(error) => return Err(error),
                    }
                    let committed = self
                        .store
                        .commit(renewed.clone(), Vec::new(), expected, Some(&lease.token), None)
                        .await
                        .map(|()| renewed)
                        .map_err(worker_renewal_error);
                    match plan_renewal(true, committed) {
                        RenewalPlan::Continue(renewed) => *deletion = renewed,
                        RenewalPlan::Lost => return Ok(None),
                        RenewalPlan::Refused(error) => return Err(error),
                    }
                }
            }
        }
    }

    /// Fold one step's outcome into the record and return its audit events.
    // formal: blocked — SystemTime supplies the transition observation. The worker effect plan binds each observed outcome to its transition and checkpoint. | worker_refusal_keeps_its_inventory_and_checkpoint
    fn apply(
        &self,
        deletion: &mut AccountDeletion,
        fence: u64,
        step: ErasureStep,
        outcome: Result<StepOutcome, ErasureFailure>,
    ) -> Result<(Vec<ErasureEvent>, Option<ErasureCheckpoint>), AccountDeletionError> {
        let at = crate::now_rfc3339();
        let observed = match outcome {
            Ok(StepOutcome::Inventoried {
                inventory,
                counts,
                checkpoint,
            }) => EffectResult::Inventoried((inventory, counts, checkpoint)),
            Ok(StepOutcome::Progressed {
                inventory,
                retry_after,
                checkpoint,
            }) => EffectResult::Progressed((inventory, retry_after, checkpoint)),
            Ok(StepOutcome::Verified {
                residue,
                checkpoint,
            }) => EffectResult::Verified((residue, checkpoint)),
            Ok(StepOutcome::Refused {
                inventory,
                reason,
                checkpoint,
            }) => EffectResult::Refused((inventory, reason, checkpoint)),
            Err(ErasureFailure::Transient { reason }) => EffectResult::Transient(reason),
            Err(ErasureFailure::Blocked { reason }) => EffectResult::Blocked(reason),
        };
        let event = match plan_step_effect(step == ErasureStep::VerifyNoResidue, observed) {
            EffectPlan::SaveInventoryThenAdvance((inventory, counts, checkpoint)) => {
                deletion.inventory = inventory;
                return Ok((vec![deletion.advance(fence, &at, counts)?], checkpoint));
            }
            EffectPlan::SaveInventoryThenDefer((inventory, retry_after, checkpoint)) => {
                deletion.inventory = inventory;
                let until = crate::rfc3339_at(SystemTime::now() + retry_after);
                deletion.defer(fence, &at, &until)?;
                return Ok((Vec::new(), checkpoint));
            }
            EffectPlan::ValidateFinalScan((residue, checkpoint)) => {
                match plan_final_scan(residue.is_zero(), checkpoint) {
                    FinalScan::Complete(evidence) => {
                        evidence.validate_completion(deletion.id.as_str(), &at)?;
                        deletion.residue = Some(residue);
                        let event = deletion.complete(fence, &at, self.tombstone_retention)?;
                        return Ok((vec![event], Some(evidence)));
                    }
                    FinalScan::BlockOnResidue => {
                        let classes = residue_classes(&residue);
                        deletion.residue = Some(residue);
                        deletion.block(fence, &at, ErasureBlock::ResidueFound { classes })?
                    }
                    FinalScan::Invalid => return Err(AccountDeletionError::Invalid),
                }
            }
            EffectPlan::SaveInventoryThenBlock((inventory, reason, checkpoint)) => {
                deletion.inventory = inventory;
                let event = deletion.block(fence, &at, reason)?;
                return Ok((vec![event], checkpoint));
            }
            EffectPlan::Invalid => return Err(AccountDeletionError::Invalid),
            EffectPlan::Retry(reason) => deletion.retry(fence, &at, reason)?,
            EffectPlan::Block(reason) => deletion.block(fence, &at, reason)?,
        };
        Ok((vec![event], None))
    }
}

/// The residue classes that keep an erasure from completing.
// formal: blocked — BTreeMap supplies the ordered collection counts. A parsed clock observation supplies empty-key evidence, and worker_policy::residue_class_names selects the classes. | residue_holds_completion_on_every_nonempty_class_or_missing_key_time
fn residue_classes(residue: &ResidueReport) -> Vec<String> {
    let records: Vec<_> = residue
        .records
        .iter()
        .map(|(name, count)| (name.as_str(), *count))
        .collect();
    let empty_key_observed = residue
        .keys
        .empty_at
        .as_deref()
        .and_then(crate::seconds_from_rfc3339)
        .is_some();
    residue_class_names(
        &records,
        residue.objects,
        residue.homes.len(),
        residue.keys.remaining,
        empty_key_observed,
    )
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
