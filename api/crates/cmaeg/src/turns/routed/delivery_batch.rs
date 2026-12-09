//! One publication for a proved contiguous prefix that has no external delivery effects.
use super::*;
use crate::turns::routed::{
    projection_store::PreparedProjection, replay_batch::NoEffectBatch,
    replay_context::ReplayContext,
};

impl RoutedDelivery {
    #[cfg(test)]
    pub(in crate::turns::routed) async fn settle_no_effect_batch(
        &self,
        context: &ReplayContext,
        lease: &mut Lease,
        batch: &NoEffectBatch,
    ) -> Result<FrameDelivery, ExecutionError> {
        self.settle_batch(context, lease, batch, false)
            .await
            .map(|(delivery, _)| delivery)
    }

    pub(in crate::turns::routed) async fn settle_no_effect_batch_for_executor(
        &self,
        context: &ReplayContext,
        lease: &mut Lease,
        batch: &NoEffectBatch,
    ) -> Result<(FrameDelivery, bool), ExecutionError> {
        self.settle_batch(context, lease, batch, true).await
    }

    async fn settle_batch(
        &self,
        context: &ReplayContext,
        lease: &mut Lease,
        batch: &NoEffectBatch,
        complete: bool,
    ) -> Result<(FrameDelivery, bool), ExecutionError> {
        batch.validate_base(lease)?;
        context.validate(lease)?;
        let (plan, target, body) = (context.plan(), context.target(), context.body());
        self.journal.require_reply_open(plan, target).await?;
        current_target(self.authority.as_ref(), plan, target).await?;
        body.validate_settlement(plan, target, &self.journal.keys, (self.journal.clock)())?;
        let frame = batch.last();
        let (mut checkpoint, custom) =
            self.frame_checkpoint(plan, target, body, lease, frame, &ReplayEffect::NoEffect)?;
        if custom.is_some() {
            return Err(ExecutionError::Invalid);
        }
        if checkpoint.terminal {
            self.journal.guard(lease).await?;
            self.observe_new_frame(plan, target, frame, &ReplayEffect::NoEffect)
                .await;
            if self.journal.activity.is_some() {
                self.journal.guard(lease).await?;
            }
            if !self.close(plan, target, lease).await? {
                return Ok((FrameDelivery::Unknown, false));
            }
        }
        checkpoint.status = DeliveryStatus::Settled { receipt: None };
        checkpoint.execution_attribution = self
            .journal
            .frame_execution_attribution(plan, target, frame, body);
        let phase = Phase::Accepted {
            response_id: frame.response_id.clone(),
            durable_cursor: Some(frame.sequence_number),
        };
        // The proposed state is validation data only. Every write below uses
        // the original lease, including any renewal during large snapshot staging.
        let mut proposed = lease.state.clone();
        proposed.delivery = Some(checkpoint.clone());
        proposed.phase = phase.clone();
        let projection = PreparedProjection::new(batch.projection(), &proposed)?;
        let reference = self
            .journal
            .stage_prepared_projection(lease, &projection)
            .await?;
        if checkpoint.terminal
            && reference.is_inline()
            && self.journal.partitions.is_none()
            && lease.partition.is_none()
            && self.journal.activity.is_none()
        {
            // The target CAS fences any successor; closing the reply record must
            // not let elapsed time extend this worker's captured authority.
            let now = (self.journal.clock)();
            if lease.state.retained_until <= now {
                return Err(ExecutionError::Expired);
            }
            if lease.state.ownership.until <= now {
                return Err(ExecutionError::LostLease);
            }
        } else {
            self.journal.guard(lease).await?;
        }
        let completed = complete
            && checkpoint.terminal
            && self.journal.partitions.is_none()
            && lease.partition.is_none();
        let mut next = lease.state.clone();
        next.projection = Some(reference);
        next.delivery = Some(checkpoint);
        next.phase = if completed {
            next.ownership.until = (self.journal.clock)();
            Phase::Completed {
                response_id: frame.response_id.clone(),
                durable_cursor: Some(frame.sequence_number),
            }
        } else {
            phase
        };
        self.journal.commit(lease, next).await?;
        if completed {
            self.journal.observe_completed(lease);
        }
        let projected = self
            .journal
            .project_execution(&plan.identity, target.launch.consumer.as_str(), lease)
            .await;
        if completed {
            projected?;
        }
        Ok((
            FrameDelivery::Settled {
                cursor: frame.sequence_number,
                receipt: None,
            },
            completed,
        ))
    }
}
