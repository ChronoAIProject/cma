use cma_operation_runner::agent_ownership::handoff_rules::{
    cleanup_stays_deferred, drain_handoff_is_admitted, handoff_ends_pacing, held_owner,
    hold_is_lifted, holds_are_checked, legacy_cleanup_is_finished, legacy_slot_change,
    unconfirmed_retirement_may_end, HeldOwner, LegacySlotChange,
};
use cma_operation_runner::agent_ownership::Settlement;

#[test]
fn only_a_legacy_drain_hands_off_under_its_deadline() {
    assert!(drain_handoff_is_admitted(false, true));
    assert!(!drain_handoff_is_admitted(false, false));
    assert!(!drain_handoff_is_admitted(true, true));
    assert!(!drain_handoff_is_admitted(true, false));
}

#[test]
fn a_settled_or_forgotten_owner_is_finished() {
    let superseded = Settlement::Superseded { newer_epoch: 8 };
    for settlement in [Settlement::Released, superseded] {
        assert!(legacy_cleanup_is_finished(Some(settlement), false));
        assert!(legacy_cleanup_is_finished(Some(settlement), true));
    }
    assert!(legacy_cleanup_is_finished(None, true));
    assert!(!legacy_cleanup_is_finished(None, false));
}

#[test]
fn a_replaced_owner_keeps_the_pacing_of_its_successor() {
    assert!(handoff_ends_pacing(Some(true)));
    assert!(!handoff_ends_pacing(Some(false)));
    assert!(!handoff_ends_pacing(None));
}

#[test]
fn a_slot_with_an_acquisition_only_loses_its_owner() {
    use LegacySlotChange::{ClearAuthority, Keep, Remove};
    for (slot, change) in [
        (Some((true, true)), ClearAuthority),
        (Some((true, false)), Remove),
        (Some((false, true)), Keep),
        (Some((false, false)), Keep),
        (None, Keep),
    ] {
        assert_eq!(legacy_slot_change(slot), change);
    }
}

#[test]
fn holds_are_compared_only_by_a_serving_member() {
    assert!(holds_are_checked(1, true));
    assert!(!holds_are_checked(0, true));
    assert!(!holds_are_checked(1, false));
}

#[test]
fn a_hold_needs_a_current_owner_with_a_new_receiver() {
    assert!(hold_is_lifted(true, true, true));
    assert!(!hold_is_lifted(false, true, true));
    assert!(!hold_is_lifted(true, false, true));
    assert!(!hold_is_lifted(true, true, false));
}

#[test]
fn a_cleared_deferral_ends_the_wait() {
    assert!(cleanup_stays_deferred(true, true));
    assert!(!cleanup_stays_deferred(true, false));
    assert!(!cleanup_stays_deferred(false, true));
}

#[test]
fn only_a_cancelled_receiver_lets_an_owner_be_replaced() {
    assert_eq!(held_owner(None), HeldOwner::Absent);
    assert_eq!(held_owner(Some((true, false))), HeldOwner::Reuse);
    assert_eq!(held_owner(Some((true, true))), HeldOwner::Reuse);
    assert_eq!(held_owner(Some((false, true))), HeldOwner::Replace);
    assert_eq!(held_owner(Some((false, false))), HeldOwner::Refuse);
}

#[test]
fn only_a_retiring_legacy_owner_without_a_cancelled_receiver_is_forgotten() {
    let mut accepted = Vec::new();
    for contained in [false, true] {
        for retiring in [false, true] {
            for cancelled in [false, true] {
                if unconfirmed_retirement_may_end(contained, retiring, cancelled) {
                    accepted.push((contained, retiring, cancelled));
                }
            }
        }
    }
    assert_eq!(accepted, [(false, true, false)]);
}
