//! Publish a start only after preparation, predecessor fencing and continuation work finish.
use super::*;
use crate::turns::routed::body::StagedBody;

pub(super) enum PreparedInput {
    Frozen(Box<FrozenTurn>),
    Staged(Box<StagedBody>),
}
impl PreparedInput {
    fn body(&self) -> &FrozenTurn {
        match self {
            Self::Frozen(body) => body,
            Self::Staged(staged) => staged.body(),
        }
    }
    fn into_body(self) -> FrozenTurn {
        match self {
            Self::Frozen(body) => *body,
            Self::Staged(staged) => staged.into_body(),
        }
    }
}

impl Dispatcher {
    pub(super) async fn start_prepared(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        prepared: PreparedInput,
        current: &Arc<ResolvedChannel>,
        acknowledgement_at: Option<tokio::time::Instant>,
    ) -> Result<FrozenTurn, ExecutionError> {
        let result = self
            .start_after_preparation(plan, target, lease, &prepared, current, acknowledgement_at)
            .await;
        if result.is_err() && lease.state.phase == Phase::Pending {
            if let PreparedInput::Staged(staged) = &prepared {
                // The guard rejects a lost claim or an unconfirmed Starting CAS.
                // Only a still-owned Pending target may retain this prepared input.
                let _ = self.journal.publish_prepared(lease, staged).await;
            }
        }
        result?;
        Ok(prepared.into_body())
    }

    async fn start_after_preparation(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        prepared: &PreparedInput,
        current: &Arc<ResolvedChannel>,
        acknowledgement_at: Option<tokio::time::Instant>,
    ) -> Result<(), ExecutionError> {
        let body = prepared.body();
        body.validate(plan, target, &self.journal.keys, (self.journal.clock)())?;
        match self.port.prepare_continuations(plan, target, body) {
            ContinuationPreparation::NoWork => {
                if self.journal.renewal_due(lease) {
                    self.journal.renew(lease).await?;
                }
            }
            ContinuationPreparation::Work(work) => {
                if let PreparedInput::Staged(staged) = prepared {
                    self.journal.publish_prepared(lease, staged).await?;
                }
                self.journal.renew_if_needed(lease).await?;
                let due = acknowledgement_at.filter(|_| {
                    body.delivery.destination.is_origin()
                        && readiness_acknowledgement::allows_acknowledgement(&body.delivery.policy)
                });
                if let Err(error) = self
                    .wait_for_preparation(plan, target, lease, current, due, work)
                    .await
                {
                    self.observe_preparation_failure(plan, target, &error).await;
                    return Err(error);
                }
            }
        }
        if lease.state.event_expires_at <= (self.journal.clock)() {
            return Err(ExecutionError::Expired);
        }
        match prepared {
            PreparedInput::Staged(staged) if lease.state.phase == Phase::Pending => {
                self.journal.start_staged(lease, staged).await
            }
            _ => self.journal.transition(lease, Phase::Starting).await,
        }
    }
}

#[cfg(test)]
#[path = "dispatcher_start_tests.rs"]
mod tests;
