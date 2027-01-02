use cma_operation_runner::agent_ownership::{
    acquisition_rules::{
        attempt_step, incumbent, member_and_owner_match, names_candidate, next_epoch,
        owner_fence_holds, owner_row_exists, placement_is_stored, prior_permit_is_needed,
        protocol_is_current, refused_permit_wrote_nothing, releases_prior_slot, reservation,
        takeover_names_owner, AttemptEnd, AttemptStep, Incumbent, OwnerChange,
    },
};

verus! {

pub fn check_incumbent() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let own = incumbent(true, true, Some("a"), "a");
    let busy = incumbent(true, false, Some("b"), "a");
    let ended = incumbent(true, true, Some("b"), "a");
    let expired = incumbent(false, false, Some("a"), "a");
    assert(own is Candidate && busy is Other && ended is Open && expired is Open); // checks incumbent_result with check_incumbent in acquisition_rules::a_live_owner_keeps_the_agent_until_its_termination_is_proved
    let exact = takeover_names_owner(true, true, Some("b"));
    let late = takeover_names_owner(false, true, Some("b"));
    let unproved = takeover_names_owner(true, false, Some("b"));
    assert(exact && !late && !unproved); // checks takeover_guard_result with check_incumbent in acquisition_rules::a_takeover_of_a_live_row_names_its_owner
}

pub fn check_stored_owner() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let mine = names_candidate(Some("a"), "a");
    let other = names_candidate(Some("b"), "a");
    let none = names_candidate(None, "a");
    assert(mine && !other && !none); // checks candidate_name_result with check_stored_owner in acquisition_rules::an_acquisition_is_found_only_under_its_own_member
    let current = protocol_is_current(1);
    let older = protocol_is_current(0);
    let newer = protocol_is_current(2);
    assert(current && !older && !newer); // checks current_protocol_result with check_stored_owner in acquisition_rules::only_the_programs_own_protocol_takes_part
    let inserted = owner_row_exists(None);
    let present = owner_row_exists(Some(true));
    let failed = owner_row_exists(Some(false));
    assert(inserted && present && !failed); // checks seeded_row_result with check_stored_owner in acquisition_rules::a_duplicate_seed_leaves_the_permanent_row
}

pub fn check_owner_slots() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let same = reservation(Some("a"), "a");
    let other = reservation(Some("b"), "a");
    let first = reservation(None, "a");
    assert(same.reclaims && same.slots == 0 && !other.reclaims && other.slots == 1 && first.slots == 1); // checks reservation_result with check_owner_slots in acquisition_rules::a_reclaim_takes_no_new_slot
    let transfer = releases_prior_slot(Some("b"), "a");
    let kept = releases_prior_slot(Some("a"), "a");
    let none = releases_prior_slot(None, "a");
    assert(transfer && !kept && !none); // checks prior_slot_result with check_owner_slots in acquisition_rules::only_a_transfer_releases_the_previous_slot
    let missing = prior_permit_is_needed(Some("b"), "a", Some("a"), None);
    let held = prior_permit_is_needed(Some("b"), "a", Some("a"), Some("b"));
    let ungated = prior_permit_is_needed(Some("b"), "a", None, None);
    let own = prior_permit_is_needed(Some("a"), "a", Some("a"), None);
    let nameless = prior_permit_is_needed(Some(""), "a", Some("a"), None);
    assert(missing && !held && !ungated && !own && !nameless); // checks prior_permit_result with check_owner_slots in acquisition_rules::a_transfer_waits_for_the_previous_members_permit
}

pub fn check_owner_grant() {
    let second = next_epoch(1);
    let last = next_epoch(i64::MAX);
    let negative = next_epoch(-1);
    assert(second == Some(2i64) && last is None && negative is None); // checks next_epoch_result with check_owner_grant in acquisition_rules::an_epoch_rises_by_one_or_grants_nothing
    let finished = attempt_step(AttemptEnd::<u8>::Committed);
    let repeated = attempt_step(AttemptEnd::KnownAbort(1u8));
    let unknown = attempt_step(AttemptEnd::Unknown(2u8));
    let failed = attempt_step(AttemptEnd::Failed(3u8));
    assert(finished is Finish && repeated == AttemptStep::Repeat(1u8) && unknown == AttemptStep::Unavailable(2u8) && failed == AttemptStep::Unavailable(3u8)); // checks attempt_step_result with check_owner_grant in acquisition_rules::an_unknown_commit_never_grants
    let whole = owner_fence_holds(2, 2);
    let partial = owner_fence_holds(1, 2);
    assert(whole && !partial); // checks owner_fence_result with check_owner_grant in acquisition_rules::a_fence_needs_every_named_owner
}

pub fn check_owner_request() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let queued = refused_permit_wrote_nothing(OwnerChange::Renew, None);
    let after = refused_permit_wrote_nothing(OwnerChange::Renew, Some("a"));
    let release = refused_permit_wrote_nothing(OwnerChange::Release, None);
    assert(queued && !after && !release); // checks refused_permit_result with check_owner_request in acquisition_rules::only_a_first_renewal_without_a_permit_wrote_nothing
    let placed = placement_is_stored("a", "a", 3, 3);
    let moved = placement_is_stored("a", "b", 3, 3);
    let shard = placement_is_stored("a", "a", 3, 4);
    let nameless = placement_is_stored("", "", 3, 3);
    assert(placed && !moved && !shard && !nameless); // checks stored_placement_result with check_owner_request in acquisition_rules::a_placement_repeats_its_parent_and_shard
}

pub fn check_member_and_owner() {
    let both = member_and_owner_match(1, 1);
    let drained = member_and_owner_match(0, 1);
    let moved = member_and_owner_match(1, 0);
    assert(both && !drained && !moved); // checks member_and_owner_result with check_member_and_owner in acquisition_rules::an_owner_check_needs_its_live_member_and_its_exact_owner
}

}
