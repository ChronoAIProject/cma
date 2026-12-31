use cma_operation_runner::agent_ownership::settlement_rules::{
    challenge_end, challenge_path, challenge_reply_is_timely, first_error_of,
    first_terminal_receiver, receiver_leaves_registry, receiver_registration, recovery_wake_is_due,
    release_admission, stopped_receiver, successor_read_end, successor_read_is_due, ChallengeEnd,
    ChallengePath, StoppedReceiver, SuccessorRead,
};
use cma_operation_runner::agent_ownership::{OwnershipError, Settlement};
use cma_operation_runner::ownership::ReceiverRegistration;
use cma_sandbox_contract::owner_protocol::{ReceiverCleanup, ReceiverConfirmationCustody};

#[test]
fn a_successor_is_read_after_an_unfinished_attempt() {
    assert!(!successor_read_is_due(false, false, false));
    assert!(successor_read_is_due(true, false, false));
    assert!(successor_read_is_due(false, true, false));
    assert!(successor_read_is_due(false, false, true));
}

#[test]
fn only_a_proven_successor_finishes_without_the_receivers() {
    let newer = Settlement::Superseded { newer_epoch: 8 };
    let missed = OwnershipError::Unavailable("no answer".into());
    for (read, end) in [
        (Ok((Some(newer), true)), SuccessorRead::Finish(newer)),
        (Ok((Some(newer), false)), SuccessorRead::FallBack),
        (Ok((None, false)), SuccessorRead::FallBack),
        (Ok((None, true)), SuccessorRead::FallBack),
        (Err(missed), SuccessorRead::FallBack),
        (
            Err(OwnershipError::Stale),
            SuccessorRead::Refuse(OwnershipError::Stale),
        ),
        (
            Err(OwnershipError::IncompatibleProtocol),
            SuccessorRead::Refuse(OwnershipError::IncompatibleProtocol),
        ),
    ] {
        assert_eq!(successor_read_end(read), end);
    }
}

#[test]
fn a_recorded_receiver_failure_bars_the_release() {
    assert_eq!(release_admission(None), Ok(()));
    let failure = OwnershipError::Unavailable("receiver".into());
    assert_eq!(release_admission(Some(failure.clone())), Err(failure));
}

#[test]
fn only_a_release_of_a_cancelled_receiver_wakes() {
    let newer = Settlement::Superseded { newer_epoch: 8 };
    assert!(recovery_wake_is_due(Settlement::Released, true, true));
    assert!(!recovery_wake_is_due(Settlement::Released, false, true));
    assert!(!recovery_wake_is_due(Settlement::Released, true, false));
    assert!(!recovery_wake_is_due(newer, true, true));
}

#[test]
fn a_receiver_registers_only_with_a_current_owner() {
    use ReceiverConfirmationCustody::{NeverSent, PossiblyDelivered, ReceiverObserved};
    use ReceiverRegistration::{Insert, Preserve, Refuse, ReplaceUnsent};
    for (current, confirmation, count, registration) in [
        (true, None, 63, Insert),
        (true, None, 64, Refuse),
        (true, Some(NeverSent), 64, ReplaceUnsent),
        (true, Some(ReceiverObserved), 64, Preserve),
        (true, Some(PossiblyDelivered), 64, Preserve),
        (false, None, 0, Refuse),
        (false, Some(NeverSent), 1, Refuse),
        (false, Some(ReceiverObserved), 1, Refuse),
    ] {
        assert_eq!(
            receiver_registration(current, confirmation, count, 64),
            registration
        );
    }
}

#[test]
fn the_earlier_deadline_ends_a_challenge() {
    assert_eq!(challenge_end(5, Some(3), true), Some(ChallengeEnd::Owner));
    assert_eq!(challenge_end(3, Some(5), true), Some(ChallengeEnd::Caller));
    assert_eq!(challenge_end(3, Some(3), true), Some(ChallengeEnd::Caller));
    assert_eq!(challenge_end(0, Some(3), true), None);
    assert_eq!(challenge_end(3, Some(0), true), None);
    assert_eq!(challenge_end(3, None, true), None);
    assert_eq!(challenge_end(3, Some(3), false), None);
}

#[test]
fn the_policy_and_the_store_choose_the_write() {
    assert_eq!(challenge_path(true, Some(7)), ChallengePath::Retained(7));
    assert_eq!(challenge_path::<u8>(true, None), ChallengePath::Owned);
    assert_eq!(challenge_path(false, Some(7)), ChallengePath::Issued(7));
    assert_eq!(challenge_path::<u8>(false, None), ChallengePath::Direct);
}

#[test]
fn a_reply_counts_only_before_its_deadline() {
    assert!(challenge_reply_is_timely(1, true));
    assert!(!challenge_reply_is_timely(0, true));
    assert!(!challenge_reply_is_timely(1, false));
}

#[test]
fn only_a_missing_proof_asks_the_running_receiver() {
    assert_eq!(
        stopped_receiver::<u8, u8>(Ok(None)),
        StoppedReceiver::AskLive
    );
    assert_eq!(
        stopped_receiver::<u8, u8>(Ok(Some(7))),
        StoppedReceiver::Settled(7)
    );
    assert_eq!(
        stopped_receiver::<u8, u8>(Err(9)),
        StoppedReceiver::Failed(9)
    );
}

#[test]
fn a_missing_receiver_stays_registered() {
    for cleanup in [
        ReceiverCleanup::Acknowledged,
        ReceiverCleanup::StoppedAfterPause,
        ReceiverCleanup::StoppedBeforeRevive,
        ReceiverCleanup::StoppedBeforeImageUpdate,
        ReceiverCleanup::StoppedAfterRetirement,
    ] {
        assert!(receiver_leaves_registry(cleanup));
    }
    assert!(!receiver_leaves_registry(ReceiverCleanup::NoReceiver));
}

#[test]
fn the_first_error_is_reported() {
    assert_eq!(first_error_of(Some("first"), "second"), "first");
    assert_eq!(first_error_of(None, "second"), "second");
}

#[test]
fn the_first_ended_receiver_keeps_its_name_and_failure() {
    let ends = [("a", None), ("b", Some("invalid")), ("c", Some("lost"))];
    assert_eq!(first_terminal_receiver(&ends), Some(("b", "invalid")));
    assert_eq!(first_terminal_receiver(&ends[2..]), Some(("c", "lost")));
    assert_eq!(first_terminal_receiver(&ends[..1]), None);
    assert_eq!(first_terminal_receiver::<&str>(&[]), None);
}
