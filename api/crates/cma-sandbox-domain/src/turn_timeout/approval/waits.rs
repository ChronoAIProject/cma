//! Approval operations of one turn and the wait that they charge to its budget.
use serde::{ser::SerializeStruct as _, Deserialize, Serialize};

use super::resolution::ApprovalResolution;
use crate::turn_timeout::approval_checks::{
    approval_clock_valid, hex, identifier, valid_approval_binding,
};
use crate::turn_timeout::state::TurnTimeoutError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("waits_spec.rs");

/// The authenticated identity of one approval operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalOperationBinding {
    pub operation_id: String,
    pub model_attempt_id: String,
    pub provider: String,
    pub authority_digest: String,
}

/// One bound operation with its last accepted provider receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalOperation {
    pub binding: ApprovalOperationBinding,
    pub registered_at_ms: i64,
    pub revision: u64,
    pub receipt_sha256: Option<String>,
    pub review_id: Option<String>,
    pub started_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub resolution: Option<ApprovalResolution>,
}

/// Limits, provider clock range and observed times of one budget.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetClock {
    pub episode_ms: i64,
    pub total_ms: i64,
    pub offset_min_ms: i64,
    pub offset_max_ms: i64,
    pub valid_until_ms: i64,
    pub admitted_at_ms: i64,
    pub observed_at_ms: i64,
}

/// What a new registration does to the budget.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    Replay,
    Refuse,
    Append { registered_at_ms: i64 },
}

/// The fields of a pending receipt that decide its effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct PendingReceipt<'a> {
    pub revision: u64,
    pub review_id: &'a str,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub sha256: &'a str,
}

/// The fields of a resolution receipt that decide its effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ResolutionReceipt<'a> {
    pub revision: u64,
    pub resolved_at_ms: i64,
    pub resolution: ApprovalResolution,
    pub sha256: &'a str,
}

/// An accepted receipt either repeats the stored one or records new service times.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingEffect {
    Replay,
    Record {
        observed_at_ms: i64,
        started_at_ms: i64,
        expires_at_ms: i64,
    },
}

/// An accepted resolution either repeats the stored one or ends the wait.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionEffect {
    Replay,
    Record {
        observed_at_ms: i64,
        ended_at_ms: i64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MAX_OPERATIONS: usize = 64;

// Rule — Two bindings are the same only when all four fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_binding_rule(left, right, same)))]
pub fn same_approval_binding(
    left: &ApprovalOperationBinding,
    right: &ApprovalOperationBinding,
) -> bool {
    left.operation_id.as_str() == right.operation_id.as_str()
        && left.model_attempt_id.as_str() == right.model_attempt_id.as_str()
        && left.provider.as_str() == right.provider.as_str()
        && left.authority_digest.as_str() == right.authority_digest.as_str()
}

// Rule — A receipt belongs to the first operation with exactly its binding.
#[cfg_attr(verus_keep_ghost, verus_spec(index =>
    ensures bound_operation_rule(operations, binding, index),
))]
pub fn bound_operation(
    operations: &[ApprovalOperation],
    binding: &ApprovalOperationBinding,
) -> Result<usize, TurnTimeoutError> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations.len(),
            forall |i: int| 0 <= i < index ==> !same_binding(#[trigger] operations@[i].binding, *binding),
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        if same_approval_binding(&operations[index].binding, binding) {
            return Ok(index);
        }
        index += 1;
    }
    Err(TurnTimeoutError::Conflict)
}

// Rule — A stored operation has a valid binding, one complete receipt or none, and ordered times inside the budget.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures approval_operation_rule(operation, clock, valid),
))]
pub fn approval_operation_valid(operation: &ApprovalOperation, clock: BudgetClock) -> bool {
    if !valid_approval_binding(
        operation.binding.operation_id.as_str(),
        operation.binding.model_attempt_id.as_str(),
        operation.binding.provider.as_str(),
        operation.binding.authority_digest.as_str(),
    ) || operation.registered_at_ms < clock.admitted_at_ms
        || operation.registered_at_ms > clock.observed_at_ms
    {
        return false;
    }
    match (
        operation.started_at_ms,
        operation.expires_at_ms,
        &operation.review_id,
        &operation.receipt_sha256,
    ) {
        (None, None, None, None) => {
            operation.revision == 0
                && operation.ended_at_ms.is_none()
                && operation.resolution.is_none()
        }
        (Some(started), Some(expires), Some(review), Some(receipt)) => {
            let ended = match (operation.ended_at_ms, operation.resolution) {
                (None, None) => true,
                (Some(ended), Some(resolution)) => {
                    0 <= ended
                        && started <= ended
                        && ended <= clock.observed_at_ms
                        && (ended <= expires || !matches!(resolution, ApprovalResolution::Approved))
                }
                _ => false,
            };
            ended
                && 0 < operation.revision
                && operation.revision <= 9_007_199_254_740_991
                && operation.registered_at_ms <= started
                && started <= clock.observed_at_ms
                && started <= expires
                && identifier(review.as_str(), 256)
                && hex(receipt.as_str(), 64)
        }
        _ => false,
    }
}

// Rule — A budget allows at most five minutes, a clock range of at most four seconds and 64 valid operations with different IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures approval_budget_rule(clock, operations, valid),
))]
pub fn approval_budget_valid(clock: BudgetClock, operations: &[ApprovalOperation]) -> bool {
    let width = clock.offset_max_ms as i128 - clock.offset_min_ms as i128;
    if clock.admitted_at_ms < 0
        || clock.observed_at_ms < clock.admitted_at_ms
        || clock.valid_until_ms < clock.admitted_at_ms
        || clock.episode_ms <= 0
        || clock.episode_ms > 300_000
        || clock.total_ms <= 0
        || clock.total_ms > 300_000
        || width < 0
        || width > 4_000
        || operations.len() > MAX_OPERATIONS
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations.len(),
            forall |i: int| 0 <= i < index ==> approval_operation_rule(#[trigger] &operations@[i], clock, true),
            forall |i: int, j: int| #![trigger operations@[i], operations@[j]] 0 <= i < j < index
                ==> operations@[i].binding.operation_id@ != operations@[j].binding.operation_id@,
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        if !approval_operation_valid(&operations[index], clock) {
            return false;
        }
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                earlier <= index,
                index < operations.len(),
                forall |i: int| 0 <= i < earlier ==> (#[trigger] operations@[i]).binding.operation_id@
                    != operations@[index as int].binding.operation_id@,
            decreases index - earlier,
        ))]
        while earlier < index {
            if operations[earlier].binding.operation_id.as_str()
                == operations[index].binding.operation_id.as_str()
            {
                return false;
            }
            earlier += 1;
        }
        index += 1;
    }
    true
}

// Rule — A known operation ID is replayed only with its exact binding; a new one needs a valid clock, a free place and time before the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures registration_rule(operations, binding, clock, deadline_at_ms, now_ms, step),
))]
pub fn registration(
    operations: &[ApprovalOperation],
    binding: &ApprovalOperationBinding,
    clock: BudgetClock,
    deadline_at_ms: Option<i64>,
    now_ms: i64,
) -> Registration {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] operations@[i]).binding.operation_id@
                != binding.operation_id@,
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        if operations[index].binding.operation_id.as_str() == binding.operation_id.as_str() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(first_with_id(operations@, binding.operation_id@, index as int));
            }
            return if same_approval_binding(&operations[index].binding, binding) {
                Registration::Replay
            } else {
                Registration::Refuse
            };
        }
        index += 1;
    }
    let registered_at_ms = later(now_ms, clock.observed_at_ms);
    let due = match deadline_at_ms {
        Some(deadline) => deadline <= registered_at_ms,
        None => false,
    };
    if !approval_clock_valid(registered_at_ms, clock.valid_until_ms)
        || operations.len() >= MAX_OPERATIONS
        || due
    {
        Registration::Refuse
    } else {
        Registration::Append { registered_at_ms }
    }
}

// Rule — A new operation keeps its binding and registration time and has no receipt yet.
#[cfg_attr(verus_keep_ghost, verus_spec(operation =>
    ensures registered_operation_rule(binding, registered_at_ms, operation),
))]
pub fn registered_operation(
    binding: ApprovalOperationBinding,
    registered_at_ms: i64,
) -> ApprovalOperation {
    ApprovalOperation {
        binding,
        registered_at_ms,
        revision: 0,
        receipt_sha256: None,
        review_id: None,
        started_at_ms: None,
        expires_at_ms: None,
        ended_at_ms: None,
        resolution: None,
    }
}

// Rule — The same receipt at the same revision is a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(replayed =>
    ensures receipt_replay_rule(operation, revision, sha256, replayed),
))]
pub fn repeats_receipt(operation: &ApprovalOperation, revision: u64, sha256: &str) -> bool {
    revision == operation.revision
        && match &operation.receipt_sha256 {
            Some(stored) => stored.as_str() == sha256,
            None => false,
        }
}

// Rule — A provider time counts in service time only while it fits the signed range.
#[cfg_attr(verus_keep_ghost, verus_spec(time => ensures service_time_rule(provider_ms, offset_ms, time)))]
pub fn service_time(provider_ms: i64, offset_ms: i64) -> Result<i64, TurnTimeoutError> {
    match provider_ms.checked_add(offset_ms) {
        Some(time) => Ok(time),
        None => Err(TurnTimeoutError::Invalid),
    }
}

// Rule — A newer pending receipt of an unresolved operation can start or shorten its wait, never restart or extend it.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures pending_effect_rule(operation, receipt, clock, now_ms, effect),
))]
pub fn pending_effect(
    operation: &ApprovalOperation,
    receipt: PendingReceipt<'_>,
    clock: BudgetClock,
    now_ms: i64,
) -> Result<PendingEffect, TurnTimeoutError> {
    if repeats_receipt(operation, receipt.revision, receipt.sha256) {
        return Ok(PendingEffect::Replay);
    }
    if receipt.revision <= operation.revision
        || operation.resolution.is_some()
        || !identifier(receipt.review_id, 256)
        || receipt.expires_at_ms < receipt.created_at_ms
    {
        return Err(TurnTimeoutError::Conflict);
    }
    let observed_at_ms = later(now_ms, clock.observed_at_ms);
    if !approval_clock_valid(observed_at_ms, clock.valid_until_ms) {
        return Err(TurnTimeoutError::Conflict);
    }
    let start = service_time(receipt.created_at_ms, clock.offset_min_ms)?;
    let latest_start = service_time(receipt.created_at_ms, clock.offset_max_ms)?;
    let expiry = service_time(receipt.expires_at_ms, clock.offset_min_ms)?;
    if start > observed_at_ms
        || latest_start < operation.registered_at_ms
        || expiry < operation.registered_at_ms
    {
        return Err(TurnTimeoutError::Conflict);
    }
    let start = match operation.started_at_ms {
        Some(previous) if previous < start => previous,
        _ => start,
    };
    let expires_at_ms = match operation.expires_at_ms {
        Some(previous) if previous < expiry => previous,
        _ => expiry,
    };
    Ok(PendingEffect::Record {
        observed_at_ms,
        started_at_ms: later(start, operation.registered_at_ms),
        expires_at_ms,
    })
}

// Rule — A newer resolution ends the open wait at its latest possible service time, and an approval must not come after the expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures resolution_effect_rule(operation, receipt, clock, now_ms, effect),
))]
pub fn resolution_effect(
    operation: &ApprovalOperation,
    receipt: ResolutionReceipt<'_>,
    clock: BudgetClock,
    now_ms: i64,
) -> Result<ResolutionEffect, TurnTimeoutError> {
    if repeats_receipt(operation, receipt.revision, receipt.sha256) {
        return Ok(ResolutionEffect::Replay);
    }
    if receipt.revision <= operation.revision || operation.resolution.is_some() {
        return Err(TurnTimeoutError::Conflict);
    }
    let Some(started_at_ms) = operation.started_at_ms else {
        return Err(TurnTimeoutError::Conflict);
    };
    let observed_at_ms = later(now_ms, clock.observed_at_ms);
    if !approval_clock_valid(observed_at_ms, clock.valid_until_ms) {
        return Err(TurnTimeoutError::Conflict);
    }
    let earliest_end = service_time(receipt.resolved_at_ms, clock.offset_min_ms)?;
    let latest_end = service_time(receipt.resolved_at_ms, clock.offset_max_ms)?;
    let ended_at_ms = if latest_end < observed_at_ms {
        latest_end
    } else {
        observed_at_ms
    };
    let approved_late = match operation.expires_at_ms {
        Some(expiry) => {
            matches!(receipt.resolution, ApprovalResolution::Approved) && ended_at_ms > expiry
        }
        None => false,
    };
    if earliest_end > observed_at_ms || ended_at_ms < started_at_ms || approved_late {
        return Err(TurnTimeoutError::Conflict);
    }
    Ok(ResolutionEffect::Record {
        observed_at_ms,
        ended_at_ms,
    })
}

// Rule — A pending receipt changes only the revision, receipt, review and wait times of its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures recorded_wait_rule(operation, revision, sha256, review_id, started_at_ms, expires_at_ms, next),
))]
pub fn with_recorded_wait(
    operation: ApprovalOperation,
    revision: u64,
    sha256: String,
    review_id: String,
    started_at_ms: i64,
    expires_at_ms: i64,
) -> ApprovalOperation {
    ApprovalOperation {
        binding: operation.binding,
        registered_at_ms: operation.registered_at_ms,
        revision,
        receipt_sha256: Some(sha256),
        review_id: Some(review_id),
        started_at_ms: Some(started_at_ms),
        expires_at_ms: Some(expires_at_ms),
        ended_at_ms: operation.ended_at_ms,
        resolution: operation.resolution,
    }
}

// Rule — A resolution changes only the revision, receipt, end and outcome of its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures recorded_resolution_rule(operation, revision, sha256, ended_at_ms, resolution, next),
))]
pub fn with_recorded_resolution(
    operation: ApprovalOperation,
    revision: u64,
    sha256: String,
    ended_at_ms: i64,
    resolution: ApprovalResolution,
) -> ApprovalOperation {
    ApprovalOperation {
        binding: operation.binding,
        registered_at_ms: operation.registered_at_ms,
        revision,
        receipt_sha256: Some(sha256),
        review_id: operation.review_id,
        started_at_ms: operation.started_at_ms,
        expires_at_ms: operation.expires_at_ms,
        ended_at_ms: Some(ended_at_ms),
        resolution: Some(resolution),
    }
}

// Rule — The turn waits since the earliest start of an operation that is not resolved.
#[cfg_attr(verus_keep_ghost, verus_spec(since => ensures open_wait_rule(operations, since)))]
pub fn open_wait_since(operations: &[ApprovalOperation]) -> Option<i64> {
    let mut since: Option<i64> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations.len(),
            open_wait_among(operations@, index as int, since),
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        let operation = &operations[index];
        if let (Some(start), None) = (operation.started_at_ms, operation.resolution) {
            since = match since {
                Some(earliest) if earliest <= start => Some(earliest),
                _ => Some(start),
            };
        }
        index += 1;
    }
    since
}

// Rule — An operation is awaited while its wait started and has no resolution.
#[cfg_attr(verus_keep_ghost, verus_spec(waiting => ensures waiting_rule(operations, waiting)))]
pub fn has_open_wait(operations: &[ApprovalOperation]) -> bool {
    open_wait_since(operations).is_some()
}

// Rule — The next waited stretch at or after a time begins where no operation waited before it, and one operation waits all through it.
#[cfg_attr(verus_keep_ghost, verus_spec(stretch => ensures next_wait_rule(operations, from, stretch)))]
pub fn next_wait(operations: &[ApprovalOperation], from: i64) -> Option<(i64, i64)> {
    let mut next: Option<(i64, i64)> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations.len(),
            match next {
                Some((start, end)) => {
                    &&& from <= start < end
                    &&& exists |k: int| 0 <= k < index && waits(#[trigger] operations@[k], start as int)
                        && wait_end(operations@[k]) == end
                    &&& forall |k: int, t: int| 0 <= k < index && from <= t < start
                        ==> !(#[trigger] waits(operations@[k], t))
                },
                None => forall |k: int, t: int| 0 <= k < index && from <= t
                    ==> !(#[trigger] waits(operations@[k], t)),
            },
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        if let Some(started) = operations[index].started_at_ms {
            let end = match operations[index].ended_at_ms {
                Some(end) => end,
                None => i64::MAX,
            };
            let start = later(started, from);
            let earlier = match next {
                Some((earliest, _)) => start < earliest,
                None => true,
            };
            if start < end && earlier {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(waits(operations@[index as int], start as int)); }
                next = Some((start, end));
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn waited_none(operations: Seq<ApprovalOperation>, left: int, right: int)
            requires
                i64::MIN <= left <= right,
                forall |time: int| left <= time < right ==> !#[trigger] waited_at(operations, time),
            ensures waited_before(operations, right) == waited_before(operations, left),
            decreases right - left,
        {
            if left < right { waited_none(operations, left, right - 1); }
        }
        proof fn waited_all(operations: Seq<ApprovalOperation>, left: int, right: int)
            requires
                i64::MIN <= left <= right,
                forall |time: int| left <= time < right ==> #[trigger] waited_at(operations, time),
            ensures waited_before(operations, right) == waited_before(operations, left) + (right - left),
            decreases right - left,
        {
            if left < right { waited_all(operations, left, right - 1); }
        }
        if let Some((start, end)) = next {
            let k = choose |k: int| 0 <= k < operations.len() && waits(#[trigger] operations@[k], start as int)
                && wait_end(operations@[k]) == end;
            assert forall |time: int| start <= time < end implies #[trigger] waited_at(operations@, time) by {
                assert(waits(operations@[k], time));
            }
            assert forall |time: int| from <= time <= start
                implies #[trigger] waited_before(operations@, time) == waited_before(operations@, from as int) by {
                waited_none(operations@, from as int, time);
            }
            assert forall |time: int| start <= time <= end
                implies #[trigger] waited_before(operations@, time)
                    == waited_before(operations@, from as int) + (time - start) by {
                waited_none(operations@, from as int, start as int);
                waited_all(operations@, start as int, time);
            }
        } else {
            assert forall |time: int| from <= time
                implies #[trigger] waited_before(operations@, time) == waited_before(operations@, from as int) by {
                waited_none(operations@, from as int, time);
            }
        }
    }
    next
}

// Rule — The consumed budget is the number of milliseconds before the later observed time in which at least one operation waited.
#[cfg_attr(verus_keep_ghost, verus_spec(consumed =>
    ensures consumed_wait_rule(operations, observed_at_ms, now_ms, consumed),
))]
pub fn consumed_wait_ms(operations: &[ApprovalOperation], observed_at_ms: i64, now_ms: i64) -> i64 {
    let until = later(now_ms, observed_at_ms);
    let mut cursor = i64::MIN;
    let mut waited: i128 = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            cursor <= until,
            waited == waited_before(operations@, cursor as int),
            0 <= waited <= cursor - i64::MIN,
        decreases until - cursor,
    ))]
    while cursor < until {
        let (start, end) = match next_wait(operations, cursor) {
            Some((start, end)) if start < until => (start, if end < until { end } else { until }),
            _ => (until, until),
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(waited_before(operations@, end as int) == waited + (end - start));
        }
        waited += end as i128 - start as i128;
        cursor = end;
    }
    if waited > i64::MAX as i128 {
        i64::MAX
    } else {
        waited as i64
    }
}

// Rule — The budget is used up at the first time before which exactly its total was waited.
#[cfg_attr(verus_keep_ghost, verus_spec(exhausted =>
    ensures budget_exhaustion_rule(operations, total_ms, exhausted),
))]
pub fn budget_exhaustion_ms(operations: &[ApprovalOperation], total_ms: i64) -> Option<i64> {
    let mut cursor = i64::MIN;
    let mut waited: i128 = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            waited == waited_before(operations@, cursor as int),
            0 <= waited <= cursor - i64::MIN,
            total_ms > 0 ==> waited < total_ms,
        decreases i64::MAX - cursor,
    ))]
    while cursor < i64::MAX {
        let Some((start, end)) = next_wait(operations, cursor) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(waited_before(operations@, i64::MAX as int) == waited);
            }
            return None;
        };
        let remaining = total_ms as i128 - waited;
        if end as i128 - start as i128 >= remaining {
            let exhausted = start as i128 + remaining;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if total_ms > 0 {
                    assert(waited_before(operations@, exhausted as int) == total_ms);
                    assert(waited_at(operations@, exhausted as int - 1));
                }
            }
            return Some(if exhausted < i64::MIN as i128 {
                i64::MIN
            } else {
                exhausted as i64
            });
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(waited_before(operations@, end as int) == waited + (end - start));
        }
        waited += end as i128 - start as i128;
        cursor = end;
    }
    None
}

// Rule — An episode ends after its allowed length or at the provider's expiry, whichever is first.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures episode_end_rule(started_at_ms, expires_at_ms, episode_ms, end),
))]
pub fn episode_end_ms(started_at_ms: i64, expires_at_ms: Option<i64>, episode_ms: i64) -> i64 {
    let end = started_at_ms as i128 + episode_ms as i128;
    let end = if end > i64::MAX as i128 {
        i64::MAX
    } else if end < i64::MIN as i128 {
        i64::MIN
    } else {
        end as i64
    };
    match expires_at_ms {
        Some(expiry) if expiry < end => expiry,
        _ => end,
    }
}

// Rule — The deadline is the earliest episode end that its operation did not beat, or the exhausted budget if that comes first.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline =>
    ensures approval_deadline_rule(operations, episode_ms, exhausted_at_ms, deadline),
))]
pub fn approval_deadline_ms(
    operations: &[ApprovalOperation],
    episode_ms: i64,
    exhausted_at_ms: Option<i64>,
) -> Option<i64> {
    let mut deadline = exhausted_at_ms;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= operations.len(),
            deadline_among(operations@, index as int, episode_ms, exhausted_at_ms, deadline),
        decreases operations.len() - index,
    ))]
    while index < operations.len() {
        let operation = &operations[index];
        if let Some(started) = operation.started_at_ms {
            let end = episode_end_ms(started, operation.expires_at_ms, episode_ms);
            let in_time = match operation.ended_at_ms {
                Some(ended) => ended <= end,
                None => false,
            };
            if !in_time {
                deadline = match deadline {
                    Some(earliest) if earliest <= end => Some(earliest),
                    _ => Some(end),
                };
            }
        }
        index += 1;
    }
    deadline
}

// Rule — The later of two observed times counts.
#[cfg_attr(verus_keep_ghost, verus_spec(time => ensures later_wait_time_rule(left, right, time)))]
pub fn later(left: i64, right: i64) -> i64 {
    if left < right {
        right
    } else {
        left
    }
}

/// The stored fields under the names of their types, so that every refusal keeps its words.
mod stored {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct ApprovalOperationBinding {
        pub(super) operation_id: String,
        pub(super) model_attempt_id: String,
        pub(super) provider: String,
        pub(super) authority_digest: String,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Operation {
        pub(super) binding: super::ApprovalOperationBinding,
        pub(super) registered_at_ms: i64,
        pub(super) revision: u64,
        pub(super) receipt_sha256: Option<String>,
        pub(super) review_id: Option<String>,
        pub(super) started_at_ms: Option<i64>,
        pub(super) expires_at_ms: Option<i64>,
        pub(super) ended_at_ms: Option<i64>,
        pub(super) resolution: Option<super::ApprovalResolution>,
    }
}

impl Serialize for ApprovalOperationBinding {
    // formal: blocked — Write the 4 stored fields of the binding in their order. | Serde | The format writes every field. | turn_timeout::stored_approval_operations_keep_every_field
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut record = serializer.serialize_struct("ApprovalOperationBinding", 4)?;
        record.serialize_field("operation_id", &self.operation_id)?;
        record.serialize_field("model_attempt_id", &self.model_attempt_id)?;
        record.serialize_field("provider", &self.provider)?;
        record.serialize_field("authority_digest", &self.authority_digest)?;
        record.end()
    }
}

impl<'de> Deserialize<'de> for ApprovalOperationBinding {
    // formal: blocked — Read the 4 stored fields of the binding and refuse any other. | Serde | The derived reader decides the accepted forms and words every refusal. | turn_timeout::stored_approval_operations_keep_every_field
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored::ApprovalOperationBinding {
            operation_id,
            model_attempt_id,
            provider,
            authority_digest,
        } = stored::ApprovalOperationBinding::deserialize(deserializer)?;
        Ok(Self {
            operation_id,
            model_attempt_id,
            provider,
            authority_digest,
        })
    }
}

impl Serialize for ApprovalOperation {
    // formal: blocked — Write the 9 stored fields of the operation in their order. | Serde | The format writes every field. | turn_timeout::stored_approval_operations_keep_every_field
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut record = serializer.serialize_struct("Operation", 9)?;
        record.serialize_field("binding", &self.binding)?;
        record.serialize_field("registered_at_ms", &self.registered_at_ms)?;
        record.serialize_field("revision", &self.revision)?;
        record.serialize_field("receipt_sha256", &self.receipt_sha256)?;
        record.serialize_field("review_id", &self.review_id)?;
        record.serialize_field("started_at_ms", &self.started_at_ms)?;
        record.serialize_field("expires_at_ms", &self.expires_at_ms)?;
        record.serialize_field("ended_at_ms", &self.ended_at_ms)?;
        record.serialize_field("resolution", &self.resolution)?;
        record.end()
    }
}

impl<'de> Deserialize<'de> for ApprovalOperation {
    // formal: blocked — Read the 9 stored fields of the operation and refuse any other. | Serde | The derived reader decides the accepted forms and words every refusal. | turn_timeout::stored_approval_operations_keep_every_field
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored::Operation {
            binding,
            registered_at_ms,
            revision,
            receipt_sha256,
            review_id,
            started_at_ms,
            expires_at_ms,
            ended_at_ms,
            resolution,
        } = stored::Operation::deserialize(deserializer)?;
        Ok(Self {
            binding,
            registered_at_ms,
            revision,
            receipt_sha256,
            review_id,
            started_at_ms,
            expires_at_ms,
            ended_at_ms,
            resolution,
        })
    }
}
