use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn decimal_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> 48 <= #[trigger] bytes[i] <= 57
}

// Positional base-ten value in unbounded integers, from the first end bytes.
pub open spec fn decimal_value(bytes: Seq<u8>, end: int) -> int
    decreases end
{
    if end <= 0 {
        0
    } else {
        10 * decimal_value(bytes, end - 1) + bytes[end - 1] as int - 48
    }
}

// For canonical digits the prefix values increase, so they are all in range
// exactly when the whole number fits.
pub open spec fn representable_prefixes(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 1 <= i <= end ==> #[trigger] decimal_value(bytes, i) <= u64::MAX as int
}

pub open spec fn canonical_removal_number_bytes(bytes: Seq<u8>) -> bool {
    bytes.len() > 0 && bytes[0] != 48 && decimal_prefix(bytes, bytes.len() as int)
        && representable_prefixes(bytes, bytes.len() as int)
}

pub open spec fn canonical_removal_number_result(bytes: Seq<u8>, result: Option<u64>) -> bool {
    &&& (result is Some <==> canonical_removal_number_bytes(bytes))
    &&& (result matches Some(number) ==> number as int == decimal_value(bytes, bytes.len() as int))
}

pub open spec fn removal_overflow_result(bytes: Seq<u8>, result: Option<u64>) -> bool {
    result is None && !canonical_removal_number_bytes(bytes)
}

pub open spec fn prefix_matched(bytes: Seq<u8>, prefix: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> #[trigger] bytes[i] == prefix[i]
}

pub open spec fn has_prefix(bytes: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= bytes.len() && prefix_matched(bytes, prefix, prefix.len() as int)
}

pub open spec fn removal_prefix_result(bytes: Seq<u8>, prefix: Seq<u8>, result: Option<&[u8]>) -> bool {
    &&& (result is Some <==> has_prefix(bytes, prefix))
    &&& (result matches Some(rest) ==> rest@ == bytes.skip(prefix.len() as int))
}

pub open spec fn removal_number_result(tail: Seq<u8>, revision: u64, origin: u64, result: bool) -> bool {
    let admission = b":remove:"@;
    let restart = b":remove-after:"@;
    let normal_number = tail.skip(admission.len() as int);
    let restart_number = tail.skip(restart.len() as int);
    let original_admission = has_prefix(tail, admission)
        && canonical_removal_number_bytes(normal_number)
        && decimal_value(normal_number, normal_number.len() as int) <= revision as int;
    let undispatched_restart = has_prefix(tail, restart)
        && canonical_removal_number_bytes(restart_number)
        && decimal_value(restart_number, restart_number.len() as int) + 1 == origin as int;
    result == (original_admission || undispatched_restart)
}

pub open spec fn removal_lease_result(lease: RemovalLease<'_>, result: bool) -> bool {
    let operation = lease.operation_id.spec_bytes();
    let label = b"workspace:"@;
    let subject = lease.workspace_id.spec_bytes();
    let raw_subject = operation.skip(label.len() as int);
    result == {
        &&& lease.removing && lease.remove_kind && lease.holder@.len() > 0
        &&& 0 < lease.originating_fence <= lease.authority_fence
        &&& has_prefix(operation, label)
        &&& has_prefix(raw_subject, subject)
        &&& removal_number_result(raw_subject.skip(subject.len() as int), lease.revision, lease.originating_fence, true)
    }
}

pub open spec fn removal_restart_result(
    lease: RemovalLease<'_>, deadline_at_ms: i64, now_ms: i64, result: bool,
) -> bool {
    exists|valid: bool| #[trigger] removal_lease_result(lease, valid)
        && result == (valid && now_ms >= deadline_at_ms)
}

}
