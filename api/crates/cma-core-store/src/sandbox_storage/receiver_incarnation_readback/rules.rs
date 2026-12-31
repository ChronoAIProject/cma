//! Rules for locating and qualifying the surviving Sandbox receiver.

use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXECUTING: &str = "op_receiver_incarnation";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ROLLBACK: &str = "op_rollback_receiver_incarnation";

/// Rule — Each operation leg reads its own persisted receiver field.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures incarnation_field_rule(phase, field)))]
pub fn incarnation_field(phase: OpExecPhase) -> &'static str {
    match phase {
        OpExecPhase::Executing => EXECUTING,
        OpExecPhase::FencingRollback => ROLLBACK,
    }
}

/// Rule — Takeover reads both reservations in executing-then-rollback order.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures receiver_reservation_fields_rule(fields)))]
pub fn receiver_reservation_fields() -> [&'static str; 2] {
    [EXECUTING, ROLLBACK]
}

/// Rule — Preserve the proposed epoch above both reservations and refuse an exhausted reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures receiver_reservation_epoch_rule(proposed, executing, rollback, epoch)))]
pub fn receiver_reservation_epoch(
    proposed: u64,
    executing: Option<i64>,
    rollback: Option<i64>,
) -> Option<u64> {
    let highest = match (executing, rollback) {
        (Some(executing), Some(rollback)) => {
            if executing > rollback {
                executing
            } else {
                rollback
            }
        }
        (Some(epoch), None) | (None, Some(epoch)) => epoch,
        (None, None) => return Some(proposed),
    };
    let successor = highest.checked_add(1)? as u64;
    Some(if proposed > successor {
        proposed
    } else {
        successor
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverExpected<'a> {
    pub operation_id: &'a str,
    pub current_fence: u64,
    pub originating_fence: u64,
    pub phase: OpExecPhase,
    pub kind: MajorOpKind,
    pub owner_member: &'a str,
    pub runtime_id: &'a str,
    pub runtime_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverBound<'a> {
    pub operation_id: &'a str,
    pub fence: u64,
    pub phase: OpExecPhase,
    pub record_member: &'a str,
    pub instance_id: &'a str,
    pub runtime_id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverRuntime<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
    pub boot_id: &'a str,
}

/// Rule — Bind only the exact owner and runtime, allowing an older fence only for an executing Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures receiver_binding_rule(expected, bound, retained, receiver, matches)))]
pub fn receiver_binding_matches(
    expected: &ReceiverExpected<'_>,
    bound: &ReceiverBound<'_>,
    retained: &ReceiverRuntime<'_>,
    receiver: &ReceiverRuntime<'_>,
) -> bool {
    let fence_matches = bound.fence == expected.current_fence
        || (matches!(expected.kind, MajorOpKind::ReviveSandbox)
            && matches!(expected.phase, OpExecPhase::Executing)
            && expected.originating_fence <= bound.fence
            && bound.fence < expected.current_fence
            && receiver.generation == expected.runtime_generation);
    bound.operation_id == expected.operation_id
        && bound.fence > 0
        && fence_matches
        && matches!(
            (bound.phase, expected.phase),
            (OpExecPhase::Executing, OpExecPhase::Executing)
                | (OpExecPhase::FencingRollback, OpExecPhase::FencingRollback)
        )
        && bound.record_member == expected.owner_member
        && bound.instance_id == expected.owner_member
        && bound.runtime_id == expected.runtime_id
        && receiver.sandbox_id == retained.sandbox_id
        && receiver.generation == retained.generation
        && receiver.home_identity == retained.home_identity
        && receiver.boot_id == retained.boot_id
}

/// Rule — Only Revive and image update read a replacement receiver context.
#[cfg_attr(verus_keep_ghost, verus_spec(refresh => ensures receiver_refresh_required_rule(kind, refresh)))]
pub fn receiver_refresh_required(kind: MajorOpKind) -> bool {
    matches!(
        kind,
        MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverRefreshLease<'a> {
    pub operation_id: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub fence: u64,
    pub originating_fence: u64,
    pub member: &'a str,
    pub deadline_at_ms: i64,
}

/// Projection — Pass every lineage field of the held lease on unchanged. Its expiry is not part of the lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(lineage => ensures refresh_lease_rule(held, lineage)))]
pub fn refresh_lease(held: LeaseObservation<'_>) -> ReceiverRefreshLease<'_> {
    ReceiverRefreshLease {
        operation_id: held.id,
        kind: held.kind,
        phase: held.phase,
        fence: held.fence,
        originating_fence: held.origin,
        member: held.owner,
        deadline_at_ms: held.deadline_ms,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverRefreshLeaseMatch {
    SameFence,
    ReviveSuccessor,
    Refuse,
}

/// Rule — A successor fence may carry forward only the original executing Revive lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures receiver_refresh_lease_rule(previous, current, action)))]
pub fn receiver_refresh_lease(
    previous: &ReceiverRefreshLease<'_>,
    current: &ReceiverRefreshLease<'_>,
) -> ReceiverRefreshLeaseMatch {
    if current.fence == previous.fence {
        return ReceiverRefreshLeaseMatch::SameFence;
    }
    if current.fence > previous.fence
        && matches!(previous.kind, MajorOpKind::ReviveSandbox)
        && matches!(current.kind, MajorOpKind::ReviveSandbox)
        && matches!(previous.phase, OpExecPhase::Executing)
        && matches!(current.phase, OpExecPhase::Executing)
        && current.operation_id == previous.operation_id
        && current.originating_fence == previous.originating_fence
        && current.member == previous.member
        && current.deadline_at_ms == previous.deadline_at_ms
    {
        ReceiverRefreshLeaseMatch::ReviveSuccessor
    } else {
        ReceiverRefreshLeaseMatch::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverRefreshAction {
    UseCurrent,
    ReadBinding,
    Refuse,
}

/// Rule — A new fence or greater epoch needs durable binding; an older epoch loses custody.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures receiver_refresh_action_rule(lease, previous_epoch, current_epoch, action)))]
pub fn receiver_refresh_action(
    lease: ReceiverRefreshLeaseMatch,
    previous_epoch: u64,
    current_epoch: u64,
) -> ReceiverRefreshAction {
    if matches!(lease, ReceiverRefreshLeaseMatch::Refuse) || current_epoch < previous_epoch {
        ReceiverRefreshAction::Refuse
    } else if matches!(lease, ReceiverRefreshLeaseMatch::SameFence)
        && current_epoch == previous_epoch
    {
        ReceiverRefreshAction::UseCurrent
    } else {
        ReceiverRefreshAction::ReadBinding
    }
}

/// Rule — Both the projected row epoch and the bound owner must match the current context.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures receiver_owner_epoch_rule(observed, bound, expected, matches)))]
pub fn receiver_owner_epoch_matches(observed: Option<i64>, bound: u64, expected: u64) -> bool {
    matches!(observed, Some(epoch) if epoch >= 0 && epoch as u64 == expected) && bound == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverReservation<'a> {
    pub operation_id: &'a str,
    pub operation_fence: i64,
    pub member: &'a str,
    pub revision: i64,
    pub generation: i64,
    pub predecessor_epoch: Option<i64>,
    pub reserved_epoch: Option<i64>,
}

/// Rule — A reservation names a valid receiver and advances any retained predecessor epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures receiver_reservation_record_rule(reservation, valid)))]
pub fn receiver_reservation_is_valid(reservation: &ReceiverReservation<'_>) -> bool {
    let predecessor = match reservation.predecessor_epoch {
        Some(epoch) if epoch <= 0 => return false,
        other => other,
    };
    let reservation_epoch_is_valid = match (predecessor, reservation.reserved_epoch) {
        (_, None) => true,
        (None, Some(reserved)) => reserved > 0,
        (Some(earlier), Some(reserved)) => reserved > earlier,
    };
    !reservation.operation_id.is_empty()
        && reservation.operation_fence > 0
        && !reservation.member.is_empty()
        && reservation.revision >= 0
        && reservation.generation > 0
        && reservation_epoch_is_valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverOwnerEpochField {
    Absent,
    Int32(i32),
    Int64(i64),
    Other,
}

/// Rule — Accept positive BSON integers of either storage width and keep missing or null absent.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures receiver_owner_epoch_field_rule(field, epoch)))]
pub fn receiver_owner_epoch_from_field(field: ReceiverOwnerEpochField) -> Result<Option<i64>, ()> {
    let epoch = match field {
        ReceiverOwnerEpochField::Absent => return Ok(None),
        ReceiverOwnerEpochField::Int32(epoch) => epoch as i64,
        ReceiverOwnerEpochField::Int64(epoch) => epoch,
        ReceiverOwnerEpochField::Other => return Err(()),
    };
    if epoch > 0 {
        Ok(Some(epoch))
    } else {
        Err(())
    }
}

/// Rule — A decoded receiver record contributes its highest observed epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(highest => ensures receiver_record_epoch_rule(predecessor, reserved, bound, highest)))]
pub fn receiver_record_highest_epoch(
    predecessor: Option<i64>,
    reserved: Option<i64>,
    bound: Option<i64>,
) -> Option<i64> {
    let highest_reservation = match (predecessor, reserved) {
        (Some(earlier), Some(reserved)) if earlier >= reserved => Some(earlier),
        (_, Some(reserved)) => Some(reserved),
        (earlier, None) => earlier,
    };
    match (highest_reservation, bound) {
        (Some(reserved), Some(bound)) if reserved >= bound => Some(reserved),
        (_, Some(bound)) => Some(bound),
        (reserved, None) => reserved,
    }
}

/// Rule — A decoded Sandbox row retains the reserved Home and revision, and any recorded runtime agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures receiver_row_reservation_rule(reserved_home, reserved_revision, reserved_runtime, row_home, row_revision, retained_runtime, matches)))]
pub fn receiver_row_matches_reservation(
    reserved_home: &str,
    reserved_revision: i64,
    reserved_runtime: &str,
    row_home: &str,
    row_revision: u64,
    retained_runtime: Option<&str>,
) -> bool {
    // Preserve the stored revision's bits for the legacy signed representation.
    let decoded_revision = if reserved_revision >= 0 {
        reserved_revision as u64
    } else {
        (reserved_revision - i64::MIN) as u64 + (i64::MAX as u64 + 1)
    };
    row_home == reserved_home
        && row_revision == decoded_revision
        && match retained_runtime {
            Some(runtime) => runtime == reserved_runtime,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverWatermark {
    Unobserved,
    Absent,
    Present { retired: bool, epoch: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverWatermarkRefusal {
    Missing,
    Retired,
}

/// Rule — Only a recorded predecessor permits a missing watermark or a retired owner.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures receiver_durable_epoch_rule(watermark, predecessor, epoch)))]
pub fn receiver_durable_epoch(
    watermark: ReceiverWatermark,
    predecessor: Option<i64>,
) -> Result<u64, ReceiverWatermarkRefusal> {
    match watermark {
        ReceiverWatermark::Unobserved if predecessor.is_none() => {
            Err(ReceiverWatermarkRefusal::Missing)
        }
        ReceiverWatermark::Present { retired: true, .. } if predecessor.is_none() => {
            Err(ReceiverWatermarkRefusal::Retired)
        }
        ReceiverWatermark::Present { epoch, .. } => Ok(epoch),
        ReceiverWatermark::Absent | ReceiverWatermark::Unobserved => Ok(0),
    }
}

/// Rule — Advance beyond the durable owner and honor the reserved floor.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures receiver_next_owner_epoch_rule(durable, reserved, epoch)))]
pub fn receiver_next_owner_epoch(durable: i64, reserved: Option<i64>) -> Option<i64> {
    let successor = durable.checked_add(1)?;
    let floor = match reserved {
        Some(value) => value,
        None => 0,
    };
    Some(if floor > successor { floor } else { successor })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverOwnerIdentity<'a> {
    pub protocol: u32,
    pub instance_id: &'a str,
    pub epoch: u64,
    pub runtime: ReceiverRuntime<'a>,
}

/// Rule — Read the Sandbox identity only for an exact durable receiver binding.
#[cfg_attr(verus_keep_ghost, verus_spec(sandbox => ensures receiver_bound_sandbox_rule(stored, selected, sandbox)))]
pub fn receiver_bound_sandbox<'a>(
    stored: &ReceiverOwnerIdentity<'a>,
    selected: &ReceiverOwnerIdentity<'_>,
) -> Option<&'a str> {
    if stored.protocol == selected.protocol
        && stored.instance_id == selected.instance_id
        && stored.epoch == selected.epoch
        && stored.runtime.sandbox_id == selected.runtime.sandbox_id
        && stored.runtime.generation == selected.runtime.generation
        && stored.runtime.home_identity == selected.runtime.home_identity
        && stored.runtime.boot_id == selected.runtime.boot_id
    {
        Some(stored.runtime.sandbox_id)
    } else {
        None
    }
}

/// Rule — Refuse a context epoch outside signed BSON and read the full owner only at the exact matched epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_owner_read_plan_rule(observed, bound, expected, result)))]
pub fn receiver_owner_read_plan(
    observed: Option<i64>,
    bound: u64,
    expected: u64,
) -> Result<bool, ()> {
    if cma_kit_mongo::integer::signed_value(expected).is_none() {
        return Err(());
    }
    Ok(receiver_owner_epoch_matches(observed, bound, expected))
}

/// Rule — Preserve the first decode error and keep both successful reservation records in phase order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires executing.is_ok() ==> rollback.requires(()),
    ensures receiver_reservation_pair_rule(executing, rollback, result)
))]
pub fn read_receiver_reservation_pair<I, E>(
    executing: Result<Option<I>, E>,
    rollback: impl FnOnce() -> Result<Option<I>, E>,
) -> Result<(Option<I>, Option<I>), E> {
    let executing = executing?;
    let rollback = rollback()?;
    Ok((executing, rollback))
}

/// Rule — Validate only a present decoded receiver and preserve the exact refusal or validation result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires decoded matches Ok(Some(record)) ==> validate.requires((record,)),
    ensures decoded_receiver_match_rule(decoded, validate, result)
))]
pub fn match_decoded_receiver<I, E>(
    decoded: Result<Option<I>, E>,
    validate: impl FnOnce(I) -> Result<bool, E>,
) -> Result<bool, E> {
    match decoded? {
        Some(record) => validate(record),
        None => Ok(false),
    }
}

/// Rule — Refuse without reading when unauthorized and return the exact authorized read result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires authorized ==> read.requires(()),
    ensures receiver_authorized_read_rule(authorized, read, result)
))]
pub fn read_receiver_if_authorized<E>(
    authorized: bool,
    read: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    if authorized {
        read()
    } else {
        Ok(false)
    }
}

/// Rule — Recheck same-fence custody and the exact target before choosing whether to read a binding.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires
        lease is SameFence ==> lease_matches.requires(()),
        !(lease is Refuse) ==> target_matches.requires(()),
    ensures receiver_refresh_claim_rule(lease, previous_epoch, current_epoch, lease_matches, target_matches, action)
))]
pub fn receiver_refresh_claim_action(
    lease: ReceiverRefreshLeaseMatch,
    previous_epoch: u64,
    current_epoch: u64,
    lease_matches: impl FnOnce() -> bool,
    target_matches: impl FnOnce() -> bool,
) -> ReceiverRefreshAction {
    match &lease {
        ReceiverRefreshLeaseMatch::Refuse => return ReceiverRefreshAction::Refuse,
        ReceiverRefreshLeaseMatch::SameFence if !lease_matches() => {
            return ReceiverRefreshAction::Refuse;
        }
        ReceiverRefreshLeaseMatch::SameFence | ReceiverRefreshLeaseMatch::ReviveSuccessor => {}
    }
    if !target_matches() {
        return ReceiverRefreshAction::Refuse;
    }
    receiver_refresh_action(lease, previous_epoch, current_epoch)
}
