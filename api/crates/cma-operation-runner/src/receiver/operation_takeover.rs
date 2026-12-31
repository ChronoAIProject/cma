use cma_sandbox_domain::{lease::ActiveOpLease, placement::WorkScope};
use cma_types::sandbox_shard_id;
use tokio::time::Instant;

use super::image_update_takeover::{observe_image_update, ImageUpdateReceiverPort};
use super::{
    cold_receiver_read, receiver_operation_expiry, revive_dispatch_read, revive_receiver_read,
    takeover_operation_scope, takeover_read, ColdReceiverRead, ReviveReceiverRead, TakeoverRead,
};
use crate::agent_ownership::remaining_ns;
use crate::fenced_timeout::OperationContext;
use crate::ownership::lease_span_is_live;

/// Store reads and target construction needed to observe a committed operation.
#[async_trait::async_trait]
pub trait OperationTakeoverPort: ImageUpdateReceiverPort {
    type HeldRow: Send + Sync;
    type ReviveDispatch: Send + Sync;

    fn placement_deadline(&self, scope: &WorkScope<'_>, shard: u16) -> Option<Instant>;

    async fn observe_lease(
        &self,
        expected: &OperationContext,
    ) -> Result<Option<(OperationContext, i64, Option<Self::HeldRow>)>, Self::Error>;

    async fn confirm_missing_lease(
        &self,
        requested: &OperationContext,
        persisted: &OperationContext,
    ) -> Result<(), Self::Error>;

    fn retained_target(&self, ctx: &OperationContext) -> Option<Self::Target>;

    /// The outer option is the cold parent observation. An observed parent
    /// may refuse the receiver without consulting the allocated path.
    fn cold_target(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
    ) -> Result<Option<Option<Self::Target>>, Self::Error>;

    fn allocated_target(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
    ) -> Result<Option<Self::Target>, Self::Error>;

    fn decode_revive_dispatch(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
    ) -> Result<Option<Self::ReviveDispatch>, Self::Error>;

    fn revive_binding_matches(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
        dispatch: &Self::ReviveDispatch,
    ) -> Result<bool, Self::Error>;

    fn revive_target(
        &self,
        ctx: &OperationContext,
        dispatch: Self::ReviveDispatch,
    ) -> Option<Self::Target>;

    async fn observe_idle_reopen(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::Target>, Self::Error>;
}

// formal: core — Read the lease once and apply the checked takeover route. | receiver::takeover_read
pub async fn observe_operation<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
) -> Result<Option<P::Grant>, P::Error> {
    let Some((persisted, until, row)) = operation_deadline(port, scope, ctx).await? else {
        return Ok(None);
    };
    let ctx = &persisted;
    let target = match takeover_read(ctx.lease.op_kind, &ctx.quiescence_target) {
        TakeoverRead::Revive => observe_revive(port, ctx, &row).await?,
        TakeoverRead::Retained => port.retained_target(ctx),
        TakeoverRead::ColdCreate => match cold_receiver_read(port.cold_target(ctx, &row)?) {
            ColdReceiverRead::Observed(target) => target,
            ColdReceiverRead::ReadAllocation => port.allocated_target(ctx, &row)?,
        },
        TakeoverRead::AllocatedCreate => port.allocated_target(ctx, &row)?,
        TakeoverRead::ImageUpdate => return observe_image_update(port, scope, ctx, until).await,
        TakeoverRead::NoReceiver => None,
    };
    let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
    Ok(target.and_then(|target| port.grant(scope, shard, target, ctx.lease.op_fence, until)))
}

// formal: core — Gate dispatch decoding on the phase, then apply the exact Revive read plan. | receiver::revive_receiver_read
pub async fn observe_revive<P: OperationTakeoverPort>(
    port: &P,
    ctx: &OperationContext,
    row: &P::HeldRow,
) -> Result<Option<P::Target>, P::Error> {
    let dispatch = if revive_dispatch_read(ctx.lease.phase) {
        port.decode_revive_dispatch(ctx, row)?
    } else {
        None
    };
    match revive_receiver_read(dispatch, &ctx.quiescence_target) {
        ReviveReceiverRead::VerifyDispatch(dispatch) => {
            if !port.revive_binding_matches(ctx, row, &dispatch)? {
                return Ok(None);
            }
            Ok(port.revive_target(ctx, dispatch))
        }
        ReviveReceiverRead::IdleReopen => port.observe_idle_reopen(ctx).await,
        ReviveReceiverRead::NoReceiver => Ok(None),
    }
}

// formal: core — Gate the Store read by scope, and check the observed claim and its expiry before acquiring a grant. | receiver::receiver_operation_expiry
pub async fn operation_deadline<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
) -> Result<Option<(OperationContext, Instant, P::HeldRow)>, P::Error> {
    let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
    if !takeover_operation_scope(
        &ctx.resource,
        ctx.owner_epoch,
        &ctx.lease.owner_member,
        scope.member_instance_id,
    ) || port.placement_deadline(scope, shard).is_none()
    {
        return Ok(None);
    }
    let started = Instant::now();
    let Some((persisted, now_ms, held)) = port.observe_lease(ctx).await? else {
        return Ok(None);
    };
    if !persisted.renews_receiver_operation(ctx) {
        return Ok(None);
    }
    let Some(expires_at_ms) = receiver_operation_expiry(
        persisted.lease.phase,
        persisted.lease.lease_until_ms,
        persisted.lease.deadline_at_ms,
        now_ms,
    ) else {
        return Ok(None);
    };
    let Some(row) = held else {
        port.confirm_missing_lease(ctx, &persisted).await?;
        return Ok(None);
    };
    let Some(until) = port.active_deadline(scope, shard, started, now_ms, expires_at_ms) else {
        return Ok(None);
    };
    let cap = started + ActiveOpLease::LEASE_DURATION;
    let until = if lease_span_is_live(remaining_ns(until, cap)) {
        cap
    } else {
        until
    };
    Ok(Some((persisted, until, row)))
}
