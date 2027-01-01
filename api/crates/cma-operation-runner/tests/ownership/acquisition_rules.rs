use cma_operation_runner::agent_ownership::acquisition_rules::{
    attempt_step, incumbent, member_and_owner_match, names_candidate, next_epoch,
    owner_fence_holds, owner_row_exists, placement_is_stored, prior_permit_is_needed,
    protocol_is_current, refused_permit_wrote_nothing, releases_prior_slot, reservation,
    takeover_names_owner, AttemptEnd, AttemptStep, Incumbent, OwnerChange, Reservation,
};

const ME: &str = "member-a";
const PEER: Option<&str> = Some("member-b");

#[test]
fn a_live_owner_keeps_the_agent_until_its_termination_is_proved() {
    for (live, terminated, previous, found) in [
        (true, false, Some(ME), Incumbent::Candidate),
        (true, true, Some(ME), Incumbent::Candidate),
        (true, false, PEER, Incumbent::Other),
        (true, true, PEER, Incumbent::Open),
        (true, false, None, Incumbent::Other),
        (false, false, Some(ME), Incumbent::Open),
        (false, true, PEER, Incumbent::Open),
        (false, false, None, Incumbent::Open),
    ] {
        assert_eq!(incumbent(live, terminated, previous, ME), found);
    }
}

#[test]
fn a_takeover_of_a_live_row_names_its_owner() {
    assert!(takeover_names_owner(true, true, PEER));
    assert!(!takeover_names_owner(false, true, PEER));
    assert!(!takeover_names_owner(true, false, PEER));
    assert!(!takeover_names_owner(true, true, None));
}

#[test]
fn an_acquisition_is_found_only_under_its_own_member() {
    assert!(names_candidate(Some(ME), ME));
    assert!(!names_candidate(PEER, ME));
    assert!(!names_candidate(None, ME));
}

#[test]
fn only_the_programs_own_protocol_takes_part() {
    let current = i64::from(cma_operation_runner::agent_ownership::PROTOCOL_VERSION);
    assert!(protocol_is_current(current));
    for other in [current - 1, current + 1, i64::MIN, i64::MAX] {
        assert!(!protocol_is_current(other));
    }
}

#[test]
fn a_duplicate_seed_leaves_the_permanent_row() {
    assert!(owner_row_exists(None));
    assert!(owner_row_exists(Some(true)));
    assert!(!owner_row_exists(Some(false)));
}

#[test]
fn a_reclaim_takes_no_new_slot() {
    let taken = |reclaims, slots| Reservation { reclaims, slots };
    assert_eq!(reservation(Some(ME), ME), taken(true, 0));
    assert_eq!(reservation(PEER, ME), taken(false, 1));
    assert_eq!(reservation(None, ME), taken(false, 1));
}

#[test]
fn only_a_transfer_releases_the_previous_slot() {
    assert!(releases_prior_slot(PEER, ME));
    assert!(!releases_prior_slot(Some(ME), ME));
    assert!(!releases_prior_slot(None, ME));
}

#[test]
fn a_transfer_waits_for_the_previous_members_permit() {
    for (previous, admitted, held, needed) in [
        (PEER, Some(ME), None, true),
        (PEER, Some(ME), Some("member-c"), true),
        (PEER, Some(ME), PEER, false),
        (PEER, None, None, false),
        (Some(ME), Some(ME), None, false),
        (Some(""), Some(ME), None, false),
        (None, Some(ME), None, false),
    ] {
        assert_eq!(prior_permit_is_needed(previous, ME, admitted, held), needed);
    }
}

#[test]
fn an_epoch_rises_by_one_or_grants_nothing() {
    assert_eq!(next_epoch(0), Some(1));
    assert_eq!(next_epoch(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(next_epoch(i64::MAX), None);
    assert_eq!(next_epoch(-1), None);
    assert_eq!(next_epoch(i64::MIN), None);
}

#[test]
fn an_unknown_commit_never_grants() {
    for (end, step) in [
        (AttemptEnd::Committed, AttemptStep::Finish),
        (
            AttemptEnd::KnownAbort("abort"),
            AttemptStep::Repeat("abort"),
        ),
        (
            AttemptEnd::Unknown("lost"),
            AttemptStep::Unavailable("lost"),
        ),
        (AttemptEnd::Failed("down"), AttemptStep::Unavailable("down")),
    ] {
        assert_eq!(attempt_step(end), step);
    }
}

#[test]
fn a_fence_needs_every_named_owner() {
    assert!(owner_fence_holds(1, 1));
    assert!(!owner_fence_holds(0, 1));
    assert!(!owner_fence_holds(2, 3));
    assert!(!owner_fence_holds(4, 3));
}

#[test]
fn only_a_first_renewal_without_a_permit_wrote_nothing() {
    assert!(refused_permit_wrote_nothing(OwnerChange::Renew, None));
    assert!(!refused_permit_wrote_nothing(
        OwnerChange::Renew,
        Some("conflict")
    ));
    assert!(!refused_permit_wrote_nothing(OwnerChange::Acquire, None));
    assert!(!refused_permit_wrote_nothing(OwnerChange::Release, None));
}

#[test]
fn a_placement_repeats_its_parent_and_shard() {
    assert!(placement_is_stored("sbx", "sbx", 7, 7));
    assert!(!placement_is_stored("sbx", "other", 7, 7));
    assert!(!placement_is_stored("sbx", "sbx", 7, 8));
    assert!(!placement_is_stored("", "", 7, 7));
}

#[test]
fn an_owner_check_needs_its_live_member_and_its_exact_owner() {
    assert!(member_and_owner_match(1, 1));
    for (member, owner) in [(0, 1), (1, 0), (0, 0), (2, 1), (1, 2)] {
        assert!(!member_and_owner_match(member, owner));
    }
}
