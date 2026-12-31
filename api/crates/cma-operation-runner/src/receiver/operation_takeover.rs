use cma_sandbox_domain::{lease::ActiveOpLease, placement::WorkScope};
use cma_types::{sandbox_shard_id, SandboxId};
use tokio::time::Instant;

use super::image_update_takeover::{observe_image_update, ImageUpdateReceiverPort};
use super::{
    active_grant_numbers_match, cold_receiver_read, idle_reopen_read, receiver_operation_expiry,
    receiver_remaining_ms, receiver_window_live, revive_dispatch_read, revive_receiver_read,
    takeover_operation_scope, takeover_read, undispatched_create_scope, ColdReceiverRead,
    IdleReopenRead, ReviveReceiverRead, TakeoverRead,
};
use crate::agent_ownership::remaining_ns;
use crate::fenced_timeout::{rollback_phase, OperationContext};
use crate::ownership::lease_span_is_live;

/// Store reads and target construction needed to observe a committed operation.
#[async_trait::async_trait]
pub trait OperationTakeoverPort: ImageUpdateReceiverPort {
    type HeldRow: Send + Sync;
    type ReviveDispatch: Send + Sync;
    type IdleReceipt: Send + Sync;
    type ParentRecord: Send + Sync;
    type ActivePurpose: Copy + Send;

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

    async fn read_idle_receipt(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::IdleReceipt>, Self::Error>;

    async fn read_idle_parent(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::ParentRecord>, Self::Error>;

    fn idle_target(
        &self,
        ctx: &OperationContext,
        parent: &Self::ParentRecord,
        receipt: &Self::IdleReceipt,
    ) -> Option<Self::Target>;

    fn idle_receipt_boots<'a>(&self, receipt: &'a Self::IdleReceipt) -> (Option<&'a str>, &'a str);

    async fn idle_binding_matches(
        &self,
        ctx: &OperationContext,
        target: &Self::Target,
    ) -> Result<bool, Self::Error>;

    async fn read_admitted_operation(
        &self,
        ctx: &OperationContext,
        shard: u16,
    ) -> Result<Option<OperationContext>, Self::Error>;

    fn sandbox_id<'a>(&self, parent: &'a Self::ParentRecord) -> &'a SandboxId;

    fn active_target(
        &self,
        parent: &Self::ParentRecord,
        member: &str,
        epoch: u64,
    ) -> Option<Self::Target>;

    async fn reserve_active(
        &self,
        scope: &WorkScope<'_>,
        parent: &Self::ParentRecord,
        epoch: u64,
        purpose: Self::ActivePurpose,
    ) -> Result<Option<ActiveGrantReadback>, Self::Error>;

    async fn read_active(
        &self,
        scope: &WorkScope<'_>,
        parent: &Self::ParentRecord,
        epoch: u64,
        purpose: Self::ActivePurpose,
    ) -> Result<Option<ActiveGrantReadback>, Self::Error>;

    async fn renew_active(
        &self,
        scope: &WorkScope<'_>,
        parent: &Self::ParentRecord,
        epoch: u64,
        purpose: Self::ActivePurpose,
    ) -> Result<Option<ActiveGrantReadback>, Self::Error>;

    fn active_grant(&self, target: Self::Target, fence: u64, until: Instant) -> Self::Grant;

    async fn confirm_cold_execution(&self, ctx: &OperationContext) -> Result<bool, Self::Error>;
    async fn confirm_cold_rollback(&self, ctx: &OperationContext) -> Result<bool, Self::Error>;
}

/// The committed Active grant coordinates and the clock sampled by the Store.
pub struct ActiveGrantReadback {
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub server_now_ms: i64,
    pub expires_at_ms: i64,
}

/// Which existing Store observation is required for a pinned Active grant.
#[derive(Clone, Copy)]
pub enum ActiveGrantCheck {
    Read,
    Renew,
}

// formal: core — Observe an Active target before placement, reserve its grant, then reconstruct the target at the committed epoch. | receiver::receiver_remaining_ms
pub async fn reserve_active<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    sandbox: &P::ParentRecord,
    observed_epoch: u64,
    purpose: P::ActivePurpose,
) -> Result<Option<P::Grant>, P::Error> {
    let shard = sandbox_shard_id(port.sandbox_id(sandbox).as_str());
    if port
        .active_target(sandbox, scope.member_instance_id, observed_epoch)
        .is_none()
        || port.placement_deadline(scope, shard).is_none()
    {
        return Ok(None);
    }
    let started = Instant::now();
    let Some(committed) = port
        .reserve_active(scope, sandbox, observed_epoch, purpose)
        .await?
    else {
        return Ok(None);
    };
    let Some(until) = active_deadline(
        port,
        scope,
        shard,
        started,
        committed.server_now_ms,
        committed.expires_at_ms,
    ) else {
        return Ok(None);
    };
    let target = port.active_target(sandbox, scope.member_instance_id, committed.owner_epoch);
    Ok(target.map(|target| port.active_grant(target, committed.write_fence, until)))
}

// formal: core — After the selected Store read or renewal, require both pinned numbers before reading the new deadline. | receiver::active_grant_numbers_match
pub async fn confirm_active<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    sandbox: &P::ParentRecord,
    purpose: P::ActivePurpose,
    check: ActiveGrantCheck,
    pinned: (u64, u64),
) -> Result<Option<Instant>, P::Error> {
    let shard = sandbox_shard_id(port.sandbox_id(sandbox).as_str());
    if port.placement_deadline(scope, shard).is_none() {
        return Ok(None);
    }
    let started = Instant::now();
    let current = match check {
        ActiveGrantCheck::Read => port.read_active(scope, sandbox, pinned.0, purpose).await?,
        ActiveGrantCheck::Renew => port.renew_active(scope, sandbox, pinned.0, purpose).await?,
    };
    let Some(current) = current else {
        return Ok(None);
    };
    if !active_grant_numbers_match((current.owner_epoch, current.write_fence), pinned) {
        return Ok(None);
    }
    Ok(active_deadline(
        port,
        scope,
        shard,
        started,
        current.server_now_ms,
        current.expires_at_ms,
    ))
}

// formal: core — Use the signed Store interval, checked clock addition and the earliest live placement deadline. | receiver::receiver_remaining_ms
pub fn active_deadline<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    shard: u16,
    started: Instant,
    server_now_ms: i64,
    expires_at_ms: i64,
) -> Option<Instant> {
    let remaining_ms = receiver_remaining_ms(expires_at_ms, server_now_ms)?;
    let database_until = started.checked_add(std::time::Duration::from_millis(remaining_ms))?;
    let until = clamp_placement(port, scope, shard, database_until)?;
    receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
        .then_some(until)
}

// formal: core — Sample placement and retain the original grant only while the earlier deadline remains live. | receiver::receiver_window_live
pub fn clamped_grant<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    shard: u16,
    target: P::Target,
    write_fence: u64,
    until: Instant,
) -> Option<P::Grant> {
    let until = clamp_placement(port, scope, shard, until)?;
    receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
        .then(|| port.active_grant(target, write_fence, until))
}

// formal: core — Sample the placement bound once and select the earlier Instant. | ownership::lease_span_is_live
fn clamp_placement<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    shard: u16,
    until: Instant,
) -> Option<Instant> {
    let placement = port.placement_deadline(scope, shard)?;
    Some(if lease_span_is_live(remaining_ns(until, placement)) {
        placement
    } else {
        until
    })
}

// formal: core — Require an eligible allocation, confirm its observed phase and apply the current placement window. | receiver::undispatched_create_scope
pub async fn observe_undispatched_create<P: OperationTakeoverPort>(
    port: &P,
    scope: &WorkScope<'_>,
    ctx: &OperationContext,
) -> Result<Option<Instant>, P::Error> {
    if !undispatched_create_scope(Some(ctx.lease.op_kind), &ctx.quiescence_target) {
        return Ok(None);
    }
    let Some((persisted, until, _)) = operation_deadline(port, scope, ctx).await? else {
        return Ok(None);
    };
    let proven = if rollback_phase(persisted.lease.phase) {
        port.confirm_cold_rollback(&persisted).await?
    } else {
        port.confirm_cold_execution(&persisted).await?
    };
    let shard = sandbox_shard_id(persisted.sandbox_id.as_str());
    let Some(until) = clamp_placement(port, scope, shard, until) else {
        return Ok(None);
    };
    Ok(
        (proven
            && receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos()))
        .then_some(until),
    )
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
        ReviveReceiverRead::IdleReopen => observe_idle_reopen(port, ctx).await,
        ReviveReceiverRead::NoReceiver => Ok(None),
    }
}

// formal: core — Compare the exact receipt boot, then read the current operation only after any required binding observation. | receiver::idle_reopen_read
async fn observe_idle_reopen<P: OperationTakeoverPort>(
    port: &P,
    ctx: &OperationContext,
) -> Result<Option<P::Target>, P::Error> {
    let Some(receipt) = port.read_idle_receipt(ctx).await? else {
        return Ok(None);
    };
    let Some(parent) = port.read_idle_parent(ctx).await? else {
        return Ok(None);
    };
    let target = port.idle_target(ctx, &parent, &receipt);
    let (previous_boot, observed_boot) = port.idle_receipt_boots(&receipt);
    let Some(IdleReopenRead {
        target,
        verify_binding_first,
    }) = idle_reopen_read(target, previous_boot, observed_boot)
    else {
        return Ok(None);
    };
    if verify_binding_first && !port.idle_binding_matches(ctx, &target).await? {
        return Ok(None);
    }

    let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
    let Some(admitted) = port.read_admitted_operation(ctx, shard).await? else {
        return Ok(None);
    };
    Ok(admitted.renews_receiver_operation(ctx).then_some(target))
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
