use cma_core_store::retirement_child_rules::*;
use vstd::prelude::*;

verus! {

pub fn observed_fence(retained: i64) {
    let unknown = child_known_fence(None);
    let unleased = child_known_fence(Some(None));
    let zero = child_known_fence(Some(Some(0)));
    let negative = child_known_fence(Some(Some(-1)));
    let present = child_known_fence(Some(Some(retained)));
    let ghost exact = unknown.is_none() && unleased == Some(None)
        && zero == Some(Some(0)) && negative.is_none()
        && (if retained >= 0 { present == Some(Some(retained as u64)) } else { present.is_none() });
    assert(exact); // checks child_known_fence_result with retirement_child_status_client::observed_fence in retirement_child_status::unleased_and_zero_are_known_but_malformed_is_unknown
}

pub fn mirrored_child_fields() {
    let valid = ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        same_id: true,
        same_status: true,
        same_revision: true,
        revision: Ok::<i64, u8>(7),
    };
    let advanced = retirement_child_status_fields(Ok(valid), "owner", "sandbox", "removed");
    let wrong_revision = retirement_child_status_fields(Ok(ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        same_id: true,
        same_status: true,
        same_revision: false,
        revision: Err(5u8),
    }), "owner", "sandbox", "removed");
    let bad_encoding = retirement_child_status_fields(Ok(ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        same_id: true,
        same_status: true,
        same_revision: true,
        revision: Err(5u8),
    }), "owner", "sandbox", "removed");
    let missing_record = retirement_child_status_fields::<u8>(Err(6), "owner", "sandbox", "removed");
    let overflow = retirement_child_status_fields(Ok(ChildStatusObservation {
        outer_owner: Ok("owner"),
        record_owner: Ok("owner"),
        record_sandbox: Ok("sandbox"),
        same_id: true,
        same_status: true,
        same_revision: true,
        revision: Ok::<i64, u8>(i64::MAX),
    }), "owner", "sandbox", "removed");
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

}
