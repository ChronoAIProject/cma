verus! {

pub open spec fn same_binding(left: ApprovalOperationBinding, right: ApprovalOperationBinding) -> bool {
    &&& left.operation_id@ == right.operation_id@
    &&& left.model_attempt_id@ == right.model_attempt_id@
    &&& left.provider@ == right.provider@
    &&& left.authority_digest@ == right.authority_digest@
}

pub open spec fn same_binding_rule(
    left: &ApprovalOperationBinding, right: &ApprovalOperationBinding, same: bool,
) -> bool {
    same == same_binding(*left, *right)
}

pub open spec fn bound_operation_rule(
    operations: &[ApprovalOperation], binding: &ApprovalOperationBinding,
    index: Result<usize, TurnTimeoutError>,
) -> bool {
    match index {
        Ok(index) => index < operations@.len() && same_binding(operations@[index as int].binding, *binding)
            && forall |i: int| 0 <= i < index ==> !same_binding(#[trigger] operations@[i].binding, *binding),
        Err(error) => error is Conflict
            && forall |i: int| 0 <= i < operations@.len() ==> !same_binding(#[trigger] operations@[i].binding, *binding),
    }
}

pub open spec fn identifier_text(text: Seq<char>, max: int) -> bool {
    &&& 0 < text.len()
    &&& vstd::utf8::encode_utf8(text).len() <= max
    &&& forall |i: int| 0 <= i < text.len()
        ==> crate::turn_timeout::approval_checks::timeout_identifier_scalar(#[trigger] text[i])
}

pub open spec fn hex_text(text: Seq<char>, len: int) -> bool {
    let bytes = vstd::utf8::encode_utf8(text);
    bytes.len() == len && forall |i: int| 0 <= i < bytes.len()
        ==> crate::turn_timeout::approval_checks::timeout_hex_byte(#[trigger] bytes[i])
}

pub open spec fn approval_operation_rule(operation: &ApprovalOperation, clock: BudgetClock, valid: bool) -> bool {
    let binding = operation.binding;
    let waiting = operation.started_at_ms is Some;
    let ended = operation.ended_at_ms is Some;
    valid == {
        &&& identifier_text(binding.operation_id@, 256)
        &&& identifier_text(binding.model_attempt_id@, 256)
        &&& identifier_text(binding.provider@, 64)
        &&& hex_text(binding.authority_digest@, 64)
        &&& clock.admitted_at_ms <= operation.registered_at_ms <= clock.observed_at_ms
        &&& operation.expires_at_ms is Some == waiting
        &&& operation.review_id is Some == waiting
        &&& operation.receipt_sha256 is Some == waiting
        &&& operation.resolution is Some == ended
        &&& ended ==> waiting
        &&& operation.revision < 0x20_0000_0000_0000 && (operation.revision > 0) == waiting
        &&& waiting ==> {
            &&& operation.registered_at_ms <= operation.started_at_ms->0 <= clock.observed_at_ms
            &&& operation.started_at_ms->0 <= operation.expires_at_ms->0
            &&& identifier_text(operation.review_id->0@, 256)
            &&& hex_text(operation.receipt_sha256->0@, 64)
        }
        &&& ended ==> {
            &&& 0 <= operation.ended_at_ms->0 <= clock.observed_at_ms
            &&& operation.started_at_ms->0 <= operation.ended_at_ms->0
            &&& operation.resolution->0 is Approved ==> operation.ended_at_ms->0 <= operation.expires_at_ms->0
        }
    }
}

pub open spec fn approval_budget_rule(
    clock: BudgetClock, operations: &[ApprovalOperation], valid: bool,
) -> bool {
    valid == {
        &&& 0 <= clock.admitted_at_ms <= clock.observed_at_ms
        &&& clock.admitted_at_ms <= clock.valid_until_ms
        &&& 0 < clock.episode_ms <= 300_000
        &&& 0 < clock.total_ms <= 300_000
        &&& 0 <= clock.offset_max_ms - clock.offset_min_ms <= 4_000
        &&& operations@.len() <= 64
        &&& forall |i: int| 0 <= i < operations@.len()
            ==> approval_operation_rule(#[trigger] &operations@[i], clock, true)
        &&& forall |i: int, j: int| #![trigger operations@[i], operations@[j]] 0 <= i < j < operations@.len()
            ==> operations@[i].binding.operation_id@ != operations@[j].binding.operation_id@
    }
}

pub open spec fn later_wait_time_rule(left: i64, right: i64, time: i64) -> bool {
    left <= time && right <= time && (time == left || time == right)
}

pub open spec fn later_time(left: i64, right: i64) -> i64 {
    if left > right { left } else { right }
}

/// The operation at `index` is the first one with this ID.
pub open spec fn first_with_id(operations: Seq<ApprovalOperation>, id: Seq<char>, index: int) -> bool {
    &&& 0 <= index < operations.len()
    &&& operations[index].binding.operation_id@ == id
    &&& forall |i: int| 0 <= i < index ==> (#[trigger] operations[i]).binding.operation_id@ != id
}

pub open spec fn registration_rule(
    operations: &[ApprovalOperation], binding: &ApprovalOperationBinding, clock: BudgetClock,
    deadline: Option<i64>, now: i64, step: Registration,
) -> bool {
    let id = binding.operation_id@;
    let known = exists |i: int| #[trigger] first_with_id(operations@, id, i);
    let observed = later_time(now, clock.observed_at_ms);
    match step {
        Registration::Replay => exists |i: int| #[trigger] first_with_id(operations@, id, i)
            && same_binding(operations@[i].binding, *binding),
        Registration::Append { registered_at_ms } => {
            &&& forall |i: int| 0 <= i < operations@.len() ==> (#[trigger] operations@[i]).binding.operation_id@ != id
            &&& registered_at_ms == observed && observed <= clock.valid_until_ms
            &&& operations@.len() < 64
            &&& deadline is Some ==> observed < deadline->0
        },
        Registration::Refuse => if known {
            exists |i: int| #[trigger] first_with_id(operations@, id, i)
                && !same_binding(operations@[i].binding, *binding)
        } else {
            observed > clock.valid_until_ms || operations@.len() >= 64
                || (deadline is Some && deadline->0 <= observed)
        },
    }
}

pub open spec fn registered_operation_rule(
    binding: ApprovalOperationBinding, registered: i64, operation: ApprovalOperation,
) -> bool {
    operation == ApprovalOperation {
        binding, registered_at_ms: registered, revision: 0, receipt_sha256: None, review_id: None,
        started_at_ms: None, expires_at_ms: None, ended_at_ms: None, resolution: None,
    }
}

pub open spec fn repeated_receipt(operation: ApprovalOperation, revision: u64, sha256: Seq<char>) -> bool {
    operation.revision == revision && operation.receipt_sha256 is Some && operation.receipt_sha256->0@ == sha256
}

pub open spec fn receipt_replay_rule(
    operation: &ApprovalOperation, revision: u64, sha256: &str, replayed: bool,
) -> bool {
    replayed == repeated_receipt(*operation, revision, sha256@)
}

pub open spec fn service_time_rule(provider: i64, offset: i64, time: Result<i64, TurnTimeoutError>) -> bool {
    let exact = provider + offset;
    if i64::MIN <= exact <= i64::MAX {
        time is Ok && time->Ok_0 == exact
    } else {
        time == Err::<i64, TurnTimeoutError>(TurnTimeoutError::Invalid)
    }
}

pub open spec fn in_service_range(provider: i64, offset: i64) -> bool {
    i64::MIN <= provider + offset <= i64::MAX
}

pub open spec fn pending_effect_rule(
    operation: &ApprovalOperation, receipt: PendingReceipt<'_>, clock: BudgetClock, now: i64,
    effect: Result<PendingEffect, TurnTimeoutError>,
) -> bool {
    let observed = later_time(now, clock.observed_at_ms);
    let eligible = {
        &&& operation.revision < receipt.revision
        &&& operation.resolution is None
        &&& identifier_text(receipt.review_id@, 256)
        &&& receipt.created_at_ms <= receipt.expires_at_ms
        &&& observed <= clock.valid_until_ms
    };
    let in_range = in_service_range(receipt.created_at_ms, clock.offset_min_ms)
        && in_service_range(receipt.created_at_ms, clock.offset_max_ms)
        && in_service_range(receipt.expires_at_ms, clock.offset_min_ms);
    let start = receipt.created_at_ms + clock.offset_min_ms;
    let expiry = receipt.expires_at_ms + clock.offset_min_ms;
    let in_time = {
        &&& start <= observed
        &&& operation.registered_at_ms <= receipt.created_at_ms + clock.offset_max_ms
        &&& operation.registered_at_ms <= expiry
    };
    if repeated_receipt(*operation, receipt.revision, receipt.sha256@) {
        effect == Ok::<PendingEffect, TurnTimeoutError>(PendingEffect::Replay)
    } else if eligible && !in_range {
        effect == Err::<PendingEffect, TurnTimeoutError>(TurnTimeoutError::Invalid)
    } else if !eligible || !in_time {
        effect == Err::<PendingEffect, TurnTimeoutError>(TurnTimeoutError::Conflict)
    } else {
        let first = if operation.started_at_ms is Some && operation.started_at_ms->0 < start {
            operation.started_at_ms->0 as int
        } else {
            start
        };
        effect is Ok && match effect->Ok_0 {
            PendingEffect::Replay => false,
            PendingEffect::Record { observed_at_ms, started_at_ms, expires_at_ms } => {
                &&& observed_at_ms == observed
                &&& started_at_ms == if first < operation.registered_at_ms { operation.registered_at_ms as int } else { first }
                &&& expires_at_ms <= expiry
                &&& operation.expires_at_ms is Some ==> expires_at_ms <= operation.expires_at_ms->0
                &&& expires_at_ms == expiry || operation.expires_at_ms == Some(expires_at_ms)
            },
        }
    }
}

pub open spec fn resolution_effect_rule(
    operation: &ApprovalOperation, receipt: ResolutionReceipt<'_>, clock: BudgetClock, now: i64,
    effect: Result<ResolutionEffect, TurnTimeoutError>,
) -> bool {
    let observed = later_time(now, clock.observed_at_ms);
    let eligible = {
        &&& operation.revision < receipt.revision
        &&& operation.resolution is None
        &&& operation.started_at_ms is Some
        &&& observed <= clock.valid_until_ms
    };
    let in_range = in_service_range(receipt.resolved_at_ms, clock.offset_min_ms)
        && in_service_range(receipt.resolved_at_ms, clock.offset_max_ms);
    let latest = receipt.resolved_at_ms + clock.offset_max_ms;
    let end = if latest < observed { latest } else { observed as int };
    let in_time = {
        &&& receipt.resolved_at_ms + clock.offset_min_ms <= observed
        &&& operation.started_at_ms->0 <= end
        &&& (receipt.resolution is Approved && operation.expires_at_ms is Some) ==> end <= operation.expires_at_ms->0
    };
    if repeated_receipt(*operation, receipt.revision, receipt.sha256@) {
        effect == Ok::<ResolutionEffect, TurnTimeoutError>(ResolutionEffect::Replay)
    } else if eligible && !in_range {
        effect == Err::<ResolutionEffect, TurnTimeoutError>(TurnTimeoutError::Invalid)
    } else if !eligible || !in_time {
        effect == Err::<ResolutionEffect, TurnTimeoutError>(TurnTimeoutError::Conflict)
    } else {
        effect is Ok && match effect->Ok_0 {
            ResolutionEffect::Replay => false,
            ResolutionEffect::Record { observed_at_ms, ended_at_ms } =>
                observed_at_ms == observed && ended_at_ms == end,
        }
    }
}

pub open spec fn recorded_wait_rule(
    operation: ApprovalOperation, revision: u64, sha256: String, review: String, started: i64, expires: i64,
    next: ApprovalOperation,
) -> bool {
    next == ApprovalOperation {
        revision, receipt_sha256: Some(sha256), review_id: Some(review), started_at_ms: Some(started),
        expires_at_ms: Some(expires), ..operation
    }
}

pub open spec fn recorded_resolution_rule(
    operation: ApprovalOperation, revision: u64, sha256: String, ended: i64, resolution: ApprovalResolution,
    next: ApprovalOperation,
) -> bool {
    next == ApprovalOperation {
        revision, receipt_sha256: Some(sha256), ended_at_ms: Some(ended), resolution: Some(resolution),
        ..operation
    }
}

pub open spec fn open_wait(operation: ApprovalOperation) -> bool {
    operation.started_at_ms is Some && operation.resolution is None
}

/// The first `count` operations.
pub open spec fn open_wait_among(
    operations: Seq<ApprovalOperation>, count: int, since: Option<i64>,
) -> bool {
    match since {
        Some(since) => {
            &&& exists |i: int| 0 <= i < count && open_wait(#[trigger] operations[i])
                && operations[i].started_at_ms->0 == since
            &&& forall |i: int| 0 <= i < count && open_wait(#[trigger] operations[i])
                ==> since <= operations[i].started_at_ms->0
        },
        None => forall |i: int| 0 <= i < count ==> !open_wait(#[trigger] operations[i]),
    }
}

pub open spec fn open_wait_rule(operations: &[ApprovalOperation], since: Option<i64>) -> bool {
    open_wait_among(operations@, operations@.len() as int, since)
}

pub open spec fn waiting_rule(operations: &[ApprovalOperation], waiting: bool) -> bool {
    waiting == exists |i: int| 0 <= i < operations@.len() && open_wait(#[trigger] operations@[i])
}

/// An operation waits from its start until its end, or without an end while it is not resolved.
pub open spec fn wait_end(operation: ApprovalOperation) -> int {
    if operation.ended_at_ms is Some { operation.ended_at_ms->0 as int } else { i64::MAX as int }
}

pub open spec fn waits(operation: ApprovalOperation, time: int) -> bool {
    operation.started_at_ms is Some && operation.started_at_ms->0 <= time < wait_end(operation)
}

pub open spec fn waited_at(operations: Seq<ApprovalOperation>, time: int) -> bool {
    exists |i: int| 0 <= i < operations.len() && #[trigger] waits(operations[i], time)
}

/// Milliseconds from `from` up to `to` in which at least one operation waited.
pub open spec fn waited_ms(operations: Seq<ApprovalOperation>, from: int, to: int) -> int
    decreases to - from,
{
    if to <= from {
        0
    } else {
        waited_ms(operations, from, to - 1) + if waited_at(operations, to - 1) { 1int } else { 0int }
    }
}

pub proof fn waited_none(operations: Seq<ApprovalOperation>, from: int, left: int, right: int)
    requires
        from <= left <= right,
        forall |time: int| left <= time < right ==> !#[trigger] waited_at(operations, time),
    ensures
        waited_ms(operations, from, right) == waited_ms(operations, from, left),
    decreases right - left,
{
    if left < right {
        waited_none(operations, from, left, right - 1);
    }
}

pub proof fn waited_all(operations: Seq<ApprovalOperation>, from: int, left: int, right: int)
    requires
        from <= left <= right,
        forall |time: int| left <= time < right ==> #[trigger] waited_at(operations, time),
    ensures
        waited_ms(operations, from, right) == waited_ms(operations, from, left) + (right - left),
    decreases right - left,
{
    if left < right {
        waited_all(operations, from, left, right - 1);
    }
}

pub open spec fn next_wait_rule(
    operations: &[ApprovalOperation], from: i64, stretch: Option<(i64, i64)>,
) -> bool {
    match stretch {
        Some((start, end)) => {
            &&& from <= start < end
            &&& forall |time: int| from <= time < start ==> !#[trigger] waited_at(operations@, time)
            &&& forall |time: int| start <= time < end ==> #[trigger] waited_at(operations@, time)
        },
        None => forall |time: int| from <= time ==> !#[trigger] waited_at(operations@, time),
    }
}

pub open spec fn consumed_wait_rule(
    operations: &[ApprovalOperation], observed: i64, now: i64, consumed: i64,
) -> bool {
    let exact = waited_ms(operations@, i64::MIN as int, later_time(now, observed) as int);
    consumed == if exact > i64::MAX { i64::MAX as int } else { exact }
}

pub open spec fn budget_exhaustion_rule(
    operations: &[ApprovalOperation], total: i64, exhausted: Option<i64>,
) -> bool {
    total > 0 ==> match exhausted {
        Some(time) => waited_at(operations@, time - 1)
            && waited_ms(operations@, i64::MIN as int, time as int) == total,
        None => waited_ms(operations@, i64::MIN as int, i64::MAX as int) < total,
    }
}

pub open spec fn episode_end(started: i64, expires: Option<i64>, episode: i64) -> int {
    let exact = started + episode;
    let end = if exact > i64::MAX { i64::MAX as int } else if exact < i64::MIN { i64::MIN as int } else { exact };
    if expires is Some && expires->0 < end { expires->0 as int } else { end }
}

pub open spec fn episode_end_rule(started: i64, expires: Option<i64>, episode: i64, end: i64) -> bool {
    end == episode_end(started, expires, episode)
}

/// This operation still has, or missed, the end of its own episode.
pub open spec fn episode_due(operation: ApprovalOperation, episode: i64) -> bool {
    operation.started_at_ms is Some && (operation.ended_at_ms is Some ==> operation.ended_at_ms->0
        > episode_end(operation.started_at_ms->0, operation.expires_at_ms, episode))
}

/// The first `count` operations.
pub open spec fn deadline_among(
    operations: Seq<ApprovalOperation>, count: int, episode: i64, exhausted: Option<i64>, deadline: Option<i64>,
) -> bool {
    match deadline {
        Some(deadline) => {
            &&& exhausted == Some(deadline) || exists |i: int| 0 <= i < count
                && episode_due(#[trigger] operations[i], episode)
                && episode_end(operations[i].started_at_ms->0, operations[i].expires_at_ms, episode) == deadline
            &&& exhausted is Some ==> deadline <= exhausted->0
            &&& forall |i: int| 0 <= i < count && episode_due(#[trigger] operations[i], episode)
                ==> deadline <= episode_end(operations[i].started_at_ms->0, operations[i].expires_at_ms, episode)
        },
        None => exhausted is None
            && forall |i: int| 0 <= i < count ==> !episode_due(#[trigger] operations[i], episode),
    }
}

pub open spec fn approval_deadline_rule(
    operations: &[ApprovalOperation], episode: i64, exhausted: Option<i64>, deadline: Option<i64>,
) -> bool {
    deadline_among(operations@, operations@.len() as int, episode, exhausted, deadline)
}

}
