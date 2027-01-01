use cma_operation_runner::agent_ownership::{
    local_custody_rules::{
        acquisitions_are_polled, activation_start, batch_maintenance_runs,
        cancellation_ended_a_live_receiver, captured_owner_holds, captured_receivers_are_readable,
        cleanup_is_quarantined, digest_owner_may_be_captured, digests_name_owner, expiry_answer,
        expiry_may_be_confirmed, fault_may_be_armed, owner_may_be_captured, poll_end,
        receiver_is_requested, request_names_owner, retirement_end, shutdown_may_settle,
        sole_receiver, sole_registered, ActivationStart, ExpiryAnswer, RetirementEnd,
    },
    maintenance_rules::ReceiverCancellation,
    OwnershipError,
};
use cma_operation_runner::ownership::OwnerIdentity;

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
fn a_request_names_the_exact_held_owner() {
    let held = OwnerIdentity {
        agent_id: "agent-a",
        instance_id: "member-a",
        epoch: 7,
        protocol: 2,
    };
    assert!(request_names_owner("member-a", held, held));
    assert!(!request_names_owner("member-b", held, held));
    let foreign = OwnerIdentity {
        instance_id: "member-b",
        ..held
    };
    assert!(!request_names_owner("member-b", held, foreign));
    for other in [
        OwnerIdentity {
            agent_id: "agent-b",
            ..held
        },
        OwnerIdentity { epoch: 8, ..held },
        OwnerIdentity {
            protocol: 1,
            ..held
        },
    ] {
        assert!(!request_names_owner("member-a", held, other));
    }
}

#[test]
fn both_digests_name_the_owner() {
    let (agent, owner) = ([1; 32], [2; 32]);
    let mut last_byte = owner;
    last_byte[31] = 3;
    assert!(digests_name_owner(&agent, &owner, &agent, &owner));
    assert!(!digests_name_owner(&agent, &owner, &agent, &last_byte));
    assert!(!digests_name_owner(&agent, &owner, &owner, &owner));
}

#[test]
fn only_a_live_receiver_is_ended_by_a_cancellation() {
    use ReceiverCancellation::{AlreadySafelyCancelled, CancelledWhileLive, NotLive};
    assert!(cancellation_ended_a_live_receiver(CancelledWhileLive));
    assert!(!cancellation_ended_a_live_receiver(AlreadySafelyCancelled));
    assert!(!cancellation_ended_a_live_receiver(NotLive));
}

#[test]
fn only_one_registered_confirmation_names_a_receiver() {
    assert_eq!(sole_registered(&[]), None);
    assert_eq!(sole_registered(&[false, false]), None);
    assert_eq!(sole_registered(&[false, true, false]), Some(1));
    assert_eq!(sole_registered(&[true, false, true]), None);
}

#[test]
fn only_the_requested_registered_receiver_is_armed() {
    let (digest, other) = ([1; 32], [2; 32]);
    assert!(receiver_is_requested(true, &digest, &digest));
    assert!(!receiver_is_requested(false, &digest, &digest));
    assert!(!receiver_is_requested(true, &digest, &other));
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

#[test]
fn a_drain_or_a_held_admission_ends_the_poll() {
    assert!(acquisitions_are_polled(false, true));
    assert!(!acquisitions_are_polled(true, true));
    assert!(!acquisitions_are_polled(false, false));
    assert!(!acquisitions_are_polled(true, false));
}

#[test]
fn only_an_unavailable_store_lets_a_poll_go_on() {
    assert_eq!(poll_end(Ok(())), Ok(()));
    assert_eq!(poll_end(Err(unavailable())), Ok(()));
    for error in refusals() {
        assert_eq!(poll_end(Err(error.clone())), Err(error));
    }
}

#[test]
fn an_expiry_needs_the_drain_and_the_local_end() {
    assert!(expiry_may_be_confirmed(true, true));
    assert!(!expiry_may_be_confirmed(true, false));
    assert!(!expiry_may_be_confirmed(false, true));
    assert!(!expiry_may_be_confirmed(false, false));
}

#[test]
fn only_a_yes_confirms_an_expiry() {
    assert_eq!(expiry_answer(Ok(true)), ExpiryAnswer::Confirmed);
    assert_eq!(expiry_answer(Ok(false)), ExpiryAnswer::Again);
    for error in refusals().into_iter().chain([unavailable()]) {
        assert_eq!(
            expiry_answer(Err(error.clone())),
            ExpiryAnswer::Refuse(error)
        );
    }
}

#[test]
fn two_digests_capture_only_the_own_current_owner() {
    assert!(digest_owner_may_be_captured(true, true, true, true));
    assert!(!digest_owner_may_be_captured(false, true, true, true));
    assert!(!digest_owner_may_be_captured(true, false, true, true));
    assert!(!digest_owner_may_be_captured(true, true, false, true));
    assert!(!digest_owner_may_be_captured(true, true, true, false));
}
