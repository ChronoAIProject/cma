use cma_operation_runner::agent_ownership::{
    local_custody_rules::{
        activation_start, batch_maintenance_runs, captured_owner_holds,
        captured_receivers_are_readable, cleanup_is_quarantined, fault_may_be_armed,
        owner_may_be_captured, retirement_end, shutdown_may_settle, sole_receiver, ActivationStart,
        RetirementEnd,
    },
    OwnershipError,
};

fn unavailable() -> OwnershipError {
    OwnershipError::Unavailable("store".into())
}

fn refusals() -> [OwnershipError; 3] {
    [
        OwnershipError::Stale,
        OwnershipError::IncompatibleProtocol,
        OwnershipError::Invalid("row".into()),
    ]
}

#[test]
fn only_the_exact_current_owner_is_captured() {
    for case in 0..8u8 {
        let (serving, same, current) = (case & 1 != 0, case & 2 != 0, case & 4 != 0);
        assert_eq!(owner_may_be_captured(serving, same, current), case == 7);
    }
}

#[test]
fn a_captured_owner_stands_only_for_itself() {
    assert!(captured_owner_holds(true, true));
    assert!(!captured_owner_holds(false, true));
    assert!(!captured_owner_holds(true, false));
}

#[test]
fn receivers_are_read_only_from_a_contained_current_owner() {
    assert!(captured_receivers_are_readable(true, true));
    assert!(!captured_receivers_are_readable(false, true));
    assert!(!captured_receivers_are_readable(true, false));
}

#[test]
fn only_a_sole_receiver_is_named() {
    assert_eq!(sole_receiver(Some("a"), false), Some("a"));
    assert_eq!(sole_receiver(Some("a"), true), None);
    assert_eq!(sole_receiver(None::<&str>, false), None);
}

#[test]
fn a_fault_is_armed_once_on_a_current_owner() {
    assert!(fault_may_be_armed(true, false));
    assert!(!fault_may_be_armed(true, true));
    assert!(!fault_may_be_armed(false, false));
}

#[test]
fn only_an_unregistered_member_is_registered() {
    use ActivationStart::{AlreadyActive, Refuse, Register};
    for serving in [false, true] {
        assert_eq!(activation_start(false, false, false, serving), Register);
        for registered in [false, true] {
            assert_eq!(activation_start(true, false, registered, serving), Refuse);
            assert_eq!(activation_start(false, true, registered, serving), Refuse);
        }
    }
    assert_eq!(activation_start(false, false, true, true), AlreadyActive);
    assert_eq!(activation_start(false, false, true, false), Refuse);
}

#[test]
fn shutdown_settles_only_after_the_drain_started() {
    assert!(shutdown_may_settle(true));
    assert!(!shutdown_may_settle(false));
}

#[test]
fn only_an_unavailable_store_keeps_a_retirement_pending() {
    assert_eq!(retirement_end(Ok(7)), RetirementEnd::Settled(7));
    assert_eq!(
        retirement_end::<u8>(Err(unavailable())),
        RetirementEnd::Pending(unavailable())
    );
    for error in refusals() {
        assert_eq!(
            retirement_end::<u8>(Err(error.clone())),
            RetirementEnd::Refused(error)
        );
    }
}

#[test]
fn only_an_unavailable_store_leaves_cleanup_pending() {
    assert!(!cleanup_is_quarantined(false, &unavailable()));
    assert!(cleanup_is_quarantined(true, &unavailable()));
    for error in refusals() {
        assert!(cleanup_is_quarantined(false, &error));
        assert!(cleanup_is_quarantined(true, &error));
    }
}

#[test]
fn batch_maintenance_needs_a_request_and_support() {
    assert!(batch_maintenance_runs(true, true));
    assert!(!batch_maintenance_runs(false, true));
    assert!(!batch_maintenance_runs(true, false));
}
