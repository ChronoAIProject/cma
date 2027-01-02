use cma_core_store::retirement_child_rules::*;
use vstd::prelude::*;

verus! {

pub fn observed_fence(retained: i64) {
    use ChildFenceObservation::*;
    let unknown = child_known_fence(LeaseWrongType);
    let unleased = child_known_fence(LeaseMissing);
    let null = child_known_fence(LeaseNull);
    let no_key = child_known_fence(FenceMissing);
    let null_key = child_known_fence(FenceNull);
    let wrong = child_known_fence(FenceWrongType);
    let zero = child_known_fence(FenceInt32(0));
    let negative = child_known_fence(FenceInt64(-1));
    let present = child_known_fence(FenceInt64(retained));
    let ghost exact = unknown.is_none() && unleased == Some(None) && null == Some(None)
        && no_key.is_none() && null_key.is_none() && wrong.is_none()
        && zero == Some(Some(0)) && negative.is_none()
        && (if retained >= 0 { present == Some(Some(retained as u64)) } else { present.is_none() });
    assert(exact); // checks child_known_fence_result with retirement_child_status_client::observed_fence in retirement_child_status::unleased_and_zero_are_known_but_malformed_is_unknown
}

fn identical(left: Option<&u8>, right: Option<&u8>) -> (same: bool)
    ensures same == (left == right),
{
    match (left, right) {
        (Some(left), Some(right)) => *left == *right,
        (None, None) => true,
        _ => false,
    }
}

pub fn mirrored_child_fields() {
    let valid = ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        id: (Some(&1u8), Some(&1u8)),
        status: (Some(&2u8), Some(&2u8)),
        mirror_revision: (Some(&3u8), Some(&3u8)),
        revision: Ok::<i64, u8>(7),
    };
    let advanced = retirement_child_status_fields(Ok(valid), "owner", "sandbox", "removed", identical);
    let wrong_revision = retirement_child_status_fields(Ok(ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        id: (Some(&1u8), Some(&1u8)),
        status: (Some(&2u8), Some(&2u8)),
        mirror_revision: (Some(&3u8), Some(&4u8)),
        revision: Err(5u8),
    }), "owner", "sandbox", "removed", identical);
    let bad_encoding = retirement_child_status_fields(Ok(ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        id: (Some(&1u8), Some(&1u8)),
        status: (Some(&2u8), Some(&2u8)),
        mirror_revision: (Some(&3u8), Some(&3u8)),
        revision: Err(5u8),
    }), "owner", "sandbox", "removed", identical);
    let missing_record = retirement_child_status_fields::<u8, u8>(Err(6), "owner", "sandbox", "removed", identical);
    let overflow = retirement_child_status_fields(Ok(ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        id: (Some(&1u8), Some(&1u8)),
        status: (Some(&2u8), Some(&2u8)),
        mirror_revision: (Some(&3u8), Some(&3u8)),
        revision: Ok::<i64, u8>(i64::MAX),
    }), "owner", "sandbox", "removed", identical);
    let ghost exact = (&advanced matches Ok(fields)
        && fields.status.0@ == "status"@ && fields.status.1@ == "removed"@
        && fields.record_status.0@ == "record.status"@ && fields.record_status.1@ == "removed"@
        && fields.revision.0@ == "revision"@ && fields.revision.1 == 8
        && fields.record_revision.0@ == "record.revision"@ && fields.record_revision.1 == 8)
        && wrong_revision == Err(ChildStatusRefusal::Lineage)
        && bad_encoding == Err(ChildStatusRefusal::Decode(5u8))
        && missing_record == Err(ChildStatusRefusal::Decode(6u8))
        && overflow == Err(ChildStatusRefusal::RevisionOverflow);
    assert(exact); // checks child_status_fields_result with retirement_child_status_client::mirrored_child_fields in retirement_child_status::retirement_keeps_lineage_refusal_and_mirrors_the_next_revision
}

pub proof fn retirement_child_status_fields_has_one_answer<
    'a, Value, E, F: Fn(Option<&'a Value>, Option<&'a Value>) -> bool,
>(
    observed: &Result<ChildStatusObservation<'a, Value, E>, E>,
    owner: &str,
    sandbox: &str,
    status: &str,
    equal: F,
    first: &Result<ChildStatusFields<'_>, ChildStatusRefusal<E>>,
    second: &Result<ChildStatusFields<'_>, ChildStatusRefusal<E>>,
)
    requires
        child_lineage_answers(observed, owner, sandbox, equal),
        child_status_fields_result(observed, owner, sandbox, status, equal, first),
        child_status_fields_result(observed, owner, sandbox, status, equal, second),
    ensures
        first == second,
{
}

}
