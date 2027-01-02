use super::*;
use crate::store::ImageUpdateEffect;
use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_takeover_anchor, image_takeover_original_read, ImageTakeoverOriginalRead,
};
use cma_operation_runner::receiver::{image_update_receiver_plan, ImageUpdateReceiverPlan};

impl MongoOperationGrant {
    // formal: blocked — Drive the exact image receiver takeover plan under the current numbered claim. | MongoDB receiver and placement reads | Read bound replacement before anchor, or the original and absent launch before granting; cap the rollback replacement at the matching anchor's deadline. | agent_manager::containment::mongo_tests::takeover::admitted_image_update_confirms_the_original_receiver_under_the_exact_attempt
    pub(super) async fn observe_image_update(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
        until: Instant,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some((parent, admitted)) = self.store.read_image_update_target(ctx).await? else {
            return Ok(None);
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        let dispatch = self.store.read_image_update_receiver_dispatch(ctx).await?;
        let (target, until) = match image_update_receiver_plan(ctx.lease.phase, dispatch) {
            ImageUpdateReceiverPlan::Replacement {
                dispatch,
                require_anchor,
            } => {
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
                let until = if require_anchor {
                    let started = Instant::now();
                    let now = self
                        .store
                        .sandbox_phases("rotating")
                        .server_time_ms()
                        .await?;
                    let anchor = self.store.read_anchored_image_rollback(ctx).await?;
                    let Some(deadline) = image_takeover_anchor(
                        target.runtime.generation,
                        anchor.map(|anchor| (anchor.generation, anchor.deadline_at_ms)),
                    ) else {
                        return Ok(None);
                    };
                    let Some(anchor_until) =
                        self.active_deadline(scope, shard, started, now, deadline)
                    else {
                        return Ok(None);
                    };
                    until.min(anchor_until)
                } else {
                    until
                };
                (target, until)
            }
            ImageUpdateReceiverPlan::Original { before_anchor } => {
                let Some(original) = ReceiverTarget::image_update_original(
                    ctx,
                    &parent,
                    &admitted.original,
                    admitted.generation,
                ) else {
                    return Ok(None);
                };
                let prior_launch = if !before_anchor {
                    self.store
                        .image_update_permit(ctx, ImageUpdateEffect::StartTarget, None)
                        .await?
                } else {
                    let anchor = self.store.read_anchored_image_rollback(ctx).await?;
                    if !image_takeover_original_read(ImageTakeoverOriginalRead::Anchor(anchor)) {
                        return Ok(None);
                    }
                    self.store
                        .image_update_launch_permit_for_rollback(
                            ctx,
                            ImageUpdateEffect::StartTarget,
                        )
                        .await?
                };
                if !image_takeover_original_read(ImageTakeoverOriginalRead::Launch(prior_launch)) {
                    return Ok(None);
                }
                (original, until)
            }
        };
        Ok(self.clamped_grant(scope, shard, target, ctx.lease.op_fence, until))
    }
}
