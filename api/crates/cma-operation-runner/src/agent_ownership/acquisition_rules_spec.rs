verus! {

pub open spec fn names_member(previous: Option<&str>, instance: &str) -> bool {
    previous matches Some(owner) && owner@ == instance@
}

pub open spec fn incumbent_result(
    live: bool, terminated: bool, previous: Option<&str>, instance: &str, found: Incumbent,
) -> bool {
    &&& (found is Candidate <==> live && names_member(previous, instance))
    &&& (found is Other <==> live && !terminated && !names_member(previous, instance))
}

pub open spec fn candidate_name_result(stored: Option<&str>, instance: &str, named: bool) -> bool {
    named <==> names_member(stored, instance)
}

pub open spec fn current_protocol_result(stored: i64, current: bool) -> bool {
    current <==> stored == PROTOCOL_VERSION
}

pub open spec fn seeded_row_result(duplicate: Option<bool>, exists: bool) -> bool {
    exists <==> duplicate != Some(false)
}

pub open spec fn reservation_result(
    previous: Option<&str>, instance: &str, reservation: Reservation,
) -> bool {
    &&& (reservation.reclaims <==> names_member(previous, instance))
    &&& (reservation.slots == if names_member(previous, instance) { 0int } else { 1int })
}

pub open spec fn prior_slot_result(previous: Option<&str>, instance: &str, releases: bool) -> bool {
    releases <==> (previous matches Some(owner) && owner@ != instance@)
}

pub open spec fn prior_permit_result(
    previous: Option<&str>, instance: &str, admitted: Option<&str>, held: Option<&str>, needed: bool,
) -> bool {
    let transfer = previous matches Some(owner) && owner@.len() > 0 && owner@ != instance@;
    let covered = held matches Some(held) && previous matches Some(owner) && held@ == owner@;
    needed <==> transfer && admitted is Some && !covered
}

pub open spec fn next_epoch_result(epoch: i64, next: Option<i64>) -> bool {
    &&& (next is Some <==> 0 <= epoch < i64::MAX)
    &&& (next matches Some(next) ==> next == epoch + 1)
}

pub open spec fn takeover_guard_result(
    live: bool, terminated: bool, previous: Option<&str>, names: bool,
) -> bool {
    names <==> live && terminated && previous is Some
}

pub open spec fn attempt_step_result<E>(end: AttemptEnd<E>, step: AttemptStep<E>) -> bool {
    &&& (step is Finish <==> end is Committed)
    &&& (end matches AttemptEnd::KnownAbort(error) ==> step == AttemptStep::Repeat(error))
    &&& (end matches AttemptEnd::Unknown(error) ==> step == AttemptStep::Unavailable(error))
    &&& (end matches AttemptEnd::Failed(error) ==> step == AttemptStep::Unavailable(error))
}

pub open spec fn refused_permit_result(
    change: OwnerChange, earlier: Option<&str>, unwritten: bool,
) -> bool {
    unwritten <==> change is Renew && earlier is None
}

pub open spec fn stored_placement_result(
    parent: &str, recorded: &str, shard: i64, expected: i64, placed: bool,
) -> bool {
    placed <==> parent@.len() > 0 && recorded@ == parent@ && shard == expected
}

pub open spec fn owner_fence_result(matched: u64, owners: usize, holds: bool) -> bool {
    holds <==> matched == owners
}

pub open spec fn member_and_owner_result(member: u64, owner: u64, holds: bool) -> bool {
    holds <==> member == 1 && owner == 1
}

}
