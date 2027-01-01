//! Rules for reserving and binding the receiver of one operation leg.

use crate::sandbox_storage::receiver_incarnation_readback::rules::{
    receiver_durable_epoch, receiver_next_owner_epoch, receiver_record_highest_epoch,
    ReceiverRuntime, ReceiverWatermark, ReceiverWatermarkRefusal, EXECUTING, ROLLBACK,
};
use cma_kit_mongo::integer::{signed_value, unsigned_value};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_incarnation_rules_spec.rs");

/// The first verified boot of a reserved receiver and its stored owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BoundBoot<'a, O> {
    pub owner: O,
    pub epoch: u64,
    pub runtime: ReceiverRuntime<'a>,
}

/// Every field of one receiver record that decides about it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverClaim<'a, O> {
    pub operation_id: &'a str,
    pub operation_fence: i64,
    pub phase: OpExecPhase,
    pub member: &'a str,
    pub revision: i64,
    pub runtime_id: &'a str,
    pub generation: i64,
    pub home_identity: &'a str,
    pub predecessor_epoch: Option<i64>,
    pub reserved_epoch: Option<i64>,
    pub bound: Option<BoundBoot<'a, O>>,
}

/// Rule — One leg is the same operation, fence, phase and member.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_receiver_leg_rule(held, proposed, same)))]
pub fn same_receiver_leg<O>(held: &ReceiverClaim<'_, O>, proposed: &ReceiverClaim<'_, O>) -> bool {
    held.operation_id == proposed.operation_id
        && held.operation_fence == proposed.operation_fence
        && matches!(
            (held.phase, proposed.phase),
            (OpExecPhase::Executing, OpExecPhase::Executing)
                | (OpExecPhase::FencingRollback, OpExecPhase::FencingRollback)
        )
        && held.member == proposed.member
}

/// Rule — One reservation names the same revision, runtime, generation and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_reserved_runtime_rule(held, proposed, same)))]
pub fn same_reserved_runtime<O>(
    held: &ReceiverClaim<'_, O>,
    proposed: &ReceiverClaim<'_, O>,
) -> bool {
    held.revision == proposed.revision
        && held.runtime_id == proposed.runtime_id
        && held.generation == proposed.generation
        && held.home_identity == proposed.home_identity
}

/// What one receiver write may do with the row it read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverStep<R, B> {
    Superseded,
    Replay(R),
    Reserve,
    Bind(B),
}

/// Rule — Replay the leg's own record, bind only its exact open reservation and reserve only without one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires held matches Some(held) ==> held.1.bound matches Some(bound) ==> same_owner.requires((bound.owner,)) && one_result_of(same_owner, bound.owner),
    ensures receiver_step_rule(held, proposed, boot, expected, current, same_owner, step)
))]
pub fn receiver_step<R, B, O, E>(
    held: Option<(R, ReceiverClaim<'_, O>)>,
    proposed: &ReceiverClaim<'_, O>,
    boot: Option<(B, &ReceiverRuntime<'_>)>,
    expected: Option<i64>,
    current: Option<i64>,
    same_owner: impl FnOnce(O) -> Result<bool, E>,
) -> Result<ReceiverStep<R, B>, E> {
    if let Some((record, claim)) = held {
        if same_receiver_leg(&claim, proposed) {
            if !same_reserved_runtime(&claim, proposed) {
                return Ok(ReceiverStep::Superseded);
            }
            if let Some(bound) = claim.bound {
                let same_boot = match &boot {
                    None => true,
                    Some((_, boot)) => {
                        boot.sandbox_id == bound.runtime.sandbox_id
                            && boot.generation == bound.runtime.generation
                            && boot.home_identity == bound.runtime.home_identity
                            && boot.boot_id == bound.runtime.boot_id
                    }
                };
                if !same_boot
                    || (expected != claim.predecessor_epoch && expected != current)
                    || current.is_none()
                    || current != signed_value(bound.epoch)
                {
                    return Ok(ReceiverStep::Superseded);
                }
                return match same_owner(bound.owner) {
                    Ok(true) => Ok(ReceiverStep::Replay(record)),
                    Ok(false) => Ok(ReceiverStep::Superseded),
                    Err(error) => Err(error),
                };
            }
            if claim.predecessor_epoch != current {
                return Ok(ReceiverStep::Superseded);
            }
            return Ok(match boot {
                None => ReceiverStep::Replay(record),
                Some((boot, _))
                    if current == expected
                        && claim.predecessor_epoch == proposed.predecessor_epoch
                        && claim.reserved_epoch == proposed.reserved_epoch
                        && proposed.bound.is_none() =>
                {
                    ReceiverStep::Bind(boot)
                }
                Some(_) => ReceiverStep::Superseded,
            });
        }
    }
    if current != expected || boot.is_some() {
        Ok(ReceiverStep::Superseded)
    } else {
        Ok(ReceiverStep::Reserve)
    }
}

/// Rule — The other leg of an image update keeps its record in the other field.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures other_incarnation_field_rule(phase, field)))]
pub fn other_incarnation_field(phase: OpExecPhase) -> &'static str {
    match phase {
        OpExecPhase::Executing => ROLLBACK,
        OpExecPhase::FencingRollback => EXECUTING,
    }
}

/// The Home of one receiver record and the highest epoch it names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeEpoch<'a> {
    pub home_identity: &'a str,
    pub highest: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct EpochExhausted;

/// Rule — Reserve one epoch above the row and every record of the same Home. Without any there is no floor.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_reserved_epoch_rule(held, other, home, current, next)))]
pub fn next_reserved_epoch(
    held: Option<HomeEpoch<'_>>,
    other: Option<HomeEpoch<'_>>,
    home: &str,
    current: Option<i64>,
) -> Result<Option<i64>, EpochExhausted> {
    let held = match held {
        Some(record) if record.home_identity == home => record.highest,
        _ => None,
    };
    let other = match other {
        Some(record) if record.home_identity == home => record.highest,
        _ => None,
    };
    match receiver_record_highest_epoch(held, other, current) {
        None => Ok(None),
        Some(i64::MAX) => Err(EpochExhausted),
        Some(highest) => Ok(Some(highest + 1)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct EpochOutOfRange;

/// Rule — A context without an owner expects no stored epoch. Any other epoch must fit the stored integer.
#[cfg_attr(verus_keep_ghost, verus_spec(expected => ensures expected_receiver_epoch_rule(owner_epoch, expected)))]
pub fn expected_receiver_epoch(owner_epoch: u64) -> Result<Option<i64>, EpochOutOfRange> {
    if owner_epoch == 0 {
        return Ok(None);
    }
    match signed_value(owner_epoch) {
        Some(epoch) => Ok(Some(epoch)),
        None => Err(EpochOutOfRange),
    }
}

/// Rule — Executing keeps the runtime generation. Only the rollback of an image update takes the next one.
#[cfg_attr(verus_keep_ghost, verus_spec(reserved => ensures reserved_generation_rule(kind, phase, generation, reserved)))]
pub fn reserved_generation(kind: MajorOpKind, phase: OpExecPhase, generation: u64) -> Option<u64> {
    match (kind, phase) {
        (_, OpExecPhase::Executing) => Some(generation),
        (MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback) => {
            if generation == u64::MAX {
                None
            } else {
                Some(generation + 1)
            }
        }
        (_, OpExecPhase::FencingRollback) => None,
    }
}

/// The held operation that a reservation must name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverOperation<'a> {
    pub resource: &'a OperationResource,
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub fence: u64,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub runtime_generation: u64,
}

/// Rule — Admit only the held Sandbox operation with its own generation, a runtime and a valid Home.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires valid_home.requires((proposed.home_identity,)), one_result_of(valid_home, proposed.home_identity),
    ensures reservation_admitted_rule(operation, proposed, valid_home, admitted)
))]
pub fn reservation_admitted<O>(
    operation: &ReceiverOperation<'_>,
    proposed: &ReceiverClaim<'_, O>,
    valid_home: impl FnOnce(&str) -> bool,
) -> bool {
    let generation = reserved_generation(
        operation.kind,
        operation.phase,
        operation.runtime_generation,
    );
    matches!(operation.resource, OperationResource::Sandbox)
        && proposed.operation_id == operation.operation_id
        && proposed.member == operation.owner_member
        && unsigned_value(proposed.operation_fence) == Some(operation.fence)
        && matches!(
            (proposed.phase, operation.phase),
            (OpExecPhase::Executing, OpExecPhase::Executing)
                | (OpExecPhase::FencingRollback, OpExecPhase::FencingRollback)
        )
        && generation.is_some()
        && generation == unsigned_value(proposed.generation)
        && !proposed.runtime_id.is_empty()
        && valid_home(proposed.home_identity)
}

/// Rule — A boot belongs to the reservation only in the held Sandbox and the reserved runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures boot_matches_reservation_rule(sandbox_id, reserved_runtime, boot_sandbox, boot_runtime, matches)))]
pub fn boot_matches_reservation(
    sandbox_id: &str,
    reserved_runtime: &str,
    boot_sandbox: &str,
    boot_runtime: &str,
) -> bool {
    boot_sandbox == sandbox_id && boot_runtime == reserved_runtime
}

/// Why a verified boot gets no owner epoch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OwnerEpochRefusal<E> {
    OtherReceiver,
    Watermark(E),
    Retired,
    Missing,
    OutOfRange,
    Exhausted,
}

/// Rule — Read the watermark only for the reserved receiver, then advance beyond it and honor the reserved floor.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch =>
    requires reserved.generation as int == boot.generation as int && reserved.home_identity@ == boot.home_identity@
        ==> observe.requires(()) && one_late(observe),
    ensures owner_epoch_refusal_rule(reserved, boot, observe, epoch)
))]
pub fn receiver_owner_epoch<O, E>(
    reserved: &ReceiverClaim<'_, O>,
    boot: &ReceiverRuntime<'_>,
    observe: impl FnOnce() -> Result<ReceiverWatermark, E>,
) -> Result<u64, OwnerEpochRefusal<E>> {
    if unsigned_value(reserved.generation) != Some(boot.generation)
        || reserved.home_identity != boot.home_identity
    {
        return Err(OwnerEpochRefusal::OtherReceiver);
    }
    let watermark = match observe() {
        Ok(watermark) => watermark,
        Err(error) => return Err(OwnerEpochRefusal::Watermark(error)),
    };
    let durable = match receiver_durable_epoch(watermark, reserved.predecessor_epoch) {
        Ok(epoch) => epoch,
        Err(ReceiverWatermarkRefusal::Retired) => return Err(OwnerEpochRefusal::Retired),
        Err(ReceiverWatermarkRefusal::Missing) => return Err(OwnerEpochRefusal::Missing),
    };
    let Some(durable) = signed_value(durable) else {
        return Err(OwnerEpochRefusal::OutOfRange);
    };
    match receiver_next_owner_epoch(durable, reserved.reserved_epoch) {
        Some(epoch) => Ok(epoch as u64),
        None => Err(OwnerEpochRefusal::Exhausted),
    }
}

/// The owner that the row must show after one receiver write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverReceipt<B> {
    Bound(B),
    Reserved(Option<i64>),
}

/// Rule — A bound record shows its owner. A reservation leaves the predecessor epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures receiver_receipt_rule(binding, predecessor, receipt)))]
pub fn receiver_receipt<B>(binding: Option<B>, predecessor: Option<i64>) -> ReceiverReceipt<B> {
    match binding {
        Some(binding) => ReceiverReceipt::Bound(binding),
        None => ReceiverReceipt::Reserved(predecessor),
    }
}

/// Rule — A stored binding is valid only for the Sandbox of its own row. The row is not read without one.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires bound is Some ==> row_id.requires(()) && one_row_id(row_id),
    ensures bound_row_matches_rule(bound, row_id, matches)
))]
pub fn bound_row_matches<'a, E>(
    bound: Option<&str>,
    row_id: impl FnOnce() -> Result<&'a str, E>,
) -> Result<bool, E> {
    let Some(bound) = bound else {
        return Ok(false);
    };
    match row_id() {
        Ok(id) => Ok(id == bound),
        Err(error) => Err(error),
    }
}

/// Rule — Only an applied or replayed write leaves a record.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures confirmed_record_rule(known, record)))]
pub fn confirmed_record<T>(known: Confirmed<T>) -> Option<T> {
    match known {
        Confirmed::Applied(record) | Confirmed::Replayed(record) => Some(record),
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

/// How one stored field must still look when the write reaches the row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FieldGuard<T> {
    Exact(T),
    Absent,
}

/// Rule — A stored field must keep its exact value and a missing field must stay missing.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures field_guard_rule(stored, guard)))]
pub fn field_guard<T>(stored: Option<T>) -> FieldGuard<T> {
    match stored {
        Some(value) => FieldGuard::Exact(value),
        None => FieldGuard::Absent,
    }
}
