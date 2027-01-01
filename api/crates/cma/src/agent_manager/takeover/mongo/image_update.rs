use super::*;
use crate::store::{ImageUpdateEffect, IMAGE_UPDATE_READS};

impl MongoOperationGrant {
    pub(super) async fn observe_image_update(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
        until: Instant,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some((parent, admitted)) = self
            .store
            .core()
            .read_image_update_target(IMAGE_UPDATE_READS, ctx)
            .await?
        else {
            return Ok(None);
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        let dispatch = self
            .store
            .core()
            .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, ctx)
            .await?;
        let (target, until) = if let Some(dispatch) = dispatch {
            let handle = layer3_adapter::RuntimeHandle::new(&dispatch.runtime_id);
            if !self
                .store
                .bound_receiver_matches(ctx, &handle, &dispatch.receiver)
                .await?
            {
                return Ok(None);
            }
            let Some(target) = ReceiverTarget::image_update_replacement(
                ctx,
                &parent,
                &admitted.original,
                admitted.generation,
                dispatch.runtime_id,
                dispatch.receiver,
            ) else {
                return Ok(None);
            };
            let until = match ctx.lease.phase {
                OpExecPhase::Executing => until,
                OpExecPhase::FencingRollback => {
                    let started = Instant::now();
                    let now = self
                        .store
                        .sandbox_phases("rotating")
                        .server_time_ms()
                        .await?;
                    let Some(anchor) = self
                        .store
                        .core()
                        .read_anchored_image_rollback(IMAGE_UPDATE_READS, ctx)
                        .await?
                    else {
                        return Ok(None);
                    };
                    if target.runtime.generation != anchor.generation {
                        return Ok(None);
                    }
                    let Some(anchor_until) =
                        self.active_deadline(scope, shard, started, now, anchor.deadline_at_ms)
                    else {
                        return Ok(None);
                    };
                    until.min(anchor_until)
                }
            };
            (target, until)
        } else {
            let Some(original) = ReceiverTarget::image_update_original(
                ctx,
                &parent,
                &admitted.original,
                admitted.generation,
            ) else {
                return Ok(None);
            };
            let prior_launch = match ctx.lease.phase {
                OpExecPhase::Executing => {
                    self.store
                        .core()
                        .image_update_permit(
                            IMAGE_UPDATE_READS,
                            ctx,
                            ImageUpdateEffect::StartTarget,
                            None,
                        )
                        .await?
                }
                OpExecPhase::FencingRollback => {
                    if self
                        .store
                        .core()
                        .read_anchored_image_rollback(IMAGE_UPDATE_READS, ctx)
                        .await?
                        .is_some()
                    {
                        return Ok(None);
                    }
                    self.store
                        .core()
                        .image_update_launch_permit_for_rollback(
                            IMAGE_UPDATE_READS,
                            ctx,
                            ImageUpdateEffect::StartTarget,
                        )
                        .await?
                }
            };
            if !matches!(prior_launch, Confirmed::Replayed(None)) {
                return Ok(None);
            }
            (original, until)
        };
        Ok(self.clamped_grant(scope, shard, target, ctx.lease.op_fence, until))
    }
}
