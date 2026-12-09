//! Publish a frame without external effects together with its projection and cursor.
use super::*;
use crate::turns::routed::{replay_context::ReplayContext, replay_projection::ReplayProjection};

impl RoutedDelivery {
    pub(in crate::turns::routed) async fn settle_no_effect(
        &self,
        context: &ReplayContext,
        lease: &mut Lease,
        frame: &RecoveryEvent,
        projection: &ReplayProjection,
    ) -> Result<Option<FrameDelivery>, ExecutionError> {
        context.validate(lease)?;
        let (plan, target, body) = (context.plan(), context.target(), context.body());
        self.journal.require_reply_open(plan, target).await?;
        current_target(self.authority.as_ref(), plan, target).await?;
        if !matches!(
            projection.pending_effect(frame)?,
            Some(ReplayEffect::NoEffect)
        ) {
            return Err(ExecutionError::Invalid);
        }
        let (mut checkpoint, custom) =
            self.frame_checkpoint(plan, target, body, lease, frame, &ReplayEffect::NoEffect)?;
        if custom.is_some() {
            return Ok(None);
        }
        crate::turns::routed::AcceptedAnswerIdentity::from_frame(
            frame,
            self.journal.accepted_answer_receipts,
        )?;
        let Phase::Accepted { durable_cursor, .. } = &lease.state.phase else {
            return Err(ExecutionError::Invalid);
        };
        if let Some(previous) = &lease.state.delivery {
            // Recovery of an earlier intent or receipt uses the existing path.
            if previous.cursor == checkpoint.cursor || !previous.status.settled() {
                return Ok(None);
            }
            if previous.terminal || Some(previous.cursor) != *durable_cursor {
                return Err(ExecutionError::Invalid);
            }
        }
        if durable_cursor.map_or(Some(0), |cursor| cursor.checked_add(1))
            != Some(frame.sequence_number)
        {
            return Err(ExecutionError::Invalid);
        }
        body.validate_settlement(plan, target, &self.journal.keys, (self.journal.clock)())?;
        if checkpoint.terminal || matches!(frame.event, ResponsesEvent::OutputTextDone { .. }) {
            self.journal.guard(lease).await?;
            self.observe_new_frame(plan, target, frame, &ReplayEffect::NoEffect)
                .await;
        }
        if checkpoint.terminal {
            self.journal.guard(lease).await?;
            if !self.close(plan, target, lease).await? {
                return Ok(Some(FrameDelivery::Unknown));
            }
        }
        let reference = self.journal.stage_projection(lease, projection).await?;
        checkpoint.status = DeliveryStatus::Settled { receipt: None };
        checkpoint.execution_attribution = self
            .journal
            .frame_execution_attribution(plan, target, frame, body);
        self.journal.guard(lease).await?;
        let mut next = lease.state.clone();
        next.projection = Some(reference);
        next.delivery = Some(checkpoint);
        next.phase = Phase::Accepted {
            response_id: frame.response_id.clone(),
            durable_cursor: Some(frame.sequence_number),
        };
        self.journal.commit(lease, next).await?;
        let _ = self
            .journal
            .project_execution(&plan.identity, target.launch.consumer.as_str(), lease)
            .await;
        Ok(Some(FrameDelivery::Settled {
            cursor: frame.sequence_number,
            receipt: None,
        }))
    }
}
