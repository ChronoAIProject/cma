use cma_sandbox_domain::placement::WorkScope;
use cma_types::sandbox_shard_id;
use tokio::time::Instant;

use super::{
    anchored_receiver_generation_matches, image_update_receiver_plan,
    original_receiver_launch_is_absent, ImageUpdateReceiverPlan,
};
use crate::agent_ownership::remaining_ns;
use crate::fenced_timeout::{Confirmed, OperationContext};
use crate::ownership::lease_span_is_live;

pub struct ImageRollbackAnchor {
    pub generation: u64,
    pub deadline_at_ms: i64,
}

#[async_trait::async_trait]
pub trait ImageUpdateReceiverPort: Sync {
    type Parent: Send;
    type Dispatch: Send + Sync;
    type Target: Send;
    type Permit;
    type Grant;
    type Error;

    async fn read_target(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::Parent>, Self::Error>;

    async fn read_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::Dispatch>, Self::Error>;

    async fn binding_matches(
        &self,
        ctx: &OperationContext,
        dispatch: &Self::Dispatch,
    ) -> Result<bool, Self::Error>;

    fn replacement(
        &self,
        ctx: &OperationContext,
        parent: &Self::Parent,
        dispatch: Self::Dispatch,
    ) -> Option<Self::Target>;

    fn original(&self, ctx: &OperationContext, parent: &Self::Parent) -> Option<Self::Target>;
    fn generation(&self, target: &Self::Target) -> u64;

    async fn server_time_ms(&self) -> Result<i64, Self::Error>;
    async fn read_anchor(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageRollbackAnchor>, Self::Error>;
    async fn original_launch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<Option<Self::Permit>>, Self::Error>;
    async fn rollback_launch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<Option<Self::Permit>>, Self::Error>;

    fn active_deadline(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        sampled_at: Instant,
        server_now_ms: i64,
        deadline_at_ms: i64,
    ) -> Option<Instant>;

    fn grant(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        target: Self::Target,
        fence: u64,
        until: Instant,
    ) -> Option<Self::Grant>;
}

// formal: core — Apply the checked image receiver plan to the actual phase and dispatch. The port owns the database, binding checks and placement. | receiver::image_update_receiver_plan
pub async fn observe_image_update<P: ImageUpdateReceiverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
    until: Instant,
) -> Result<Option<P::Grant>, P::Error> {
    let Some(parent) = port.read_target(ctx).await? else {
        return Ok(None);
    };
    let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
    let dispatch = port.read_dispatch(ctx).await?;
    let (target, until) = match image_update_receiver_plan(ctx.lease.phase, dispatch) {
        ImageUpdateReceiverPlan::Replacement {
            dispatch,
            require_anchor,
        } => {
            if !port.binding_matches(ctx, &dispatch).await? {
                return Ok(None);
            }
            let Some(target) = port.replacement(ctx, &parent, dispatch) else {
                return Ok(None);
            };
            let until = if require_anchor {
                let sampled_at = Instant::now();
                let now_ms = port.server_time_ms().await?;
                let Some(anchor) = port.read_anchor(ctx).await? else {
                    return Ok(None);
                };
                if !anchored_receiver_generation_matches(
                    port.generation(&target),
                    anchor.generation,
                ) {
                    return Ok(None);
                }
                let Some(anchor_until) =
                    port.active_deadline(scope, shard, sampled_at, now_ms, anchor.deadline_at_ms)
                else {
                    return Ok(None);
                };
                if lease_span_is_live(remaining_ns(until, anchor_until)) {
                    anchor_until
                } else {
                    until
                }
            } else {
                until
            };
            (target, until)
        }
        ImageUpdateReceiverPlan::Original { before_anchor } => {
            let Some(target) = port.original(ctx, &parent) else {
                return Ok(None);
            };
            let prior_launch = if before_anchor {
                if port.read_anchor(ctx).await?.is_some() {
                    return Ok(None);
                }
                port.rollback_launch(ctx).await?
            } else {
                port.original_launch(ctx).await?
            };
            if !original_receiver_launch_is_absent(prior_launch_evidence(&prior_launch)) {
                return Ok(None);
            }
            (target, until)
        }
    };
    Ok(port.grant(scope, shard, target, ctx.lease.op_fence, until))
}

// The receiver rule consumes only the confirmed disposition and presence of its permit.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_update_takeover_spec.rs");

// Rule — Retain the confirmation tag, with permit presence observed only on replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prior_launch_evidence_result(launch, result)))]
pub fn prior_launch_evidence<Permit>(
    launch: &Confirmed<Option<Permit>>,
) -> super::ImageUpdateLaunchRead {
    use super::ImageUpdateLaunchRead;
    match launch {
        Confirmed::Applied(_) => ImageUpdateLaunchRead::Applied,
        Confirmed::Replayed(permit) => ImageUpdateLaunchRead::Replayed {
            permit_present: permit.is_some(),
        },
        Confirmed::StaleFence => ImageUpdateLaunchRead::StaleFence,
        Confirmed::Superseded => ImageUpdateLaunchRead::Superseded,
    }
}
