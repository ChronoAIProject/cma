use cma_core_store::agent_commands::queued_cancellation::rules::{
    lane_covers_source, next_attempt, prior_observation_holds, receipt_order, receipt_place,
    same_intent, source_superseded, withdrawal_observation, AttemptEnd, NextAttempt, Observation,
    ReceiptPlace,
};

const LARGEST: u64 = i64::MAX as u64;

#[test]
fn a_receipt_answers_only_its_own_request() {
    assert!(same_intent("fingerprint", "fingerprint"));
    assert!(!same_intent("fingerprint", "Fingerprint"));
    assert!(!same_intent("", "fingerprint"));
}

#[test]
fn only_a_replay_in_a_turn_compares_one_revision_back() {
    // A current observation needs no comparison, whatever the other facts are.
    for (retained, in_turn) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(
            withdrawal_observation(true, retained, in_turn, 7, 8),
            Observation::Current
        );
        assert_eq!(
            withdrawal_observation(false, retained, in_turn, 7, 8),
            if retained && in_turn {
                Observation::ComparePrior(7)
            } else {
                Observation::Stale
            }
        );
    }
    for stored in [0, 6, 7, 9, u64::MAX] {
        assert_eq!(
            withdrawal_observation(false, true, true, 7, stored),
            Observation::Stale
        );
    }
    assert_eq!(
        withdrawal_observation(false, true, true, u64::MAX, 0),
        Observation::Stale
    );
}

#[test]
fn the_earlier_agent_must_be_the_observed_one() {
    assert!(prior_observation_holds(true, true));
    assert!(!prior_observation_holds(false, true));
    assert!(!prior_observation_holds(true, false));
    assert!(!prior_observation_holds(false, false));
}

#[test]
fn only_a_later_message_is_superseded() {
    assert!(source_superseded(5, 6));
    assert!(!source_superseded(5, 5));
    // A message below the expected revision is refused by the withdrawal itself.
    assert!(!source_superseded(5, 4));
}

#[test]
fn the_lane_has_given_out_the_message_order() {
    assert!(lane_covers_source(4, 4));
    assert!(lane_covers_source(5, 4));
    assert!(!lane_covers_source(3, 4));
}

#[test]
fn the_receipt_takes_the_next_order() {
    assert_eq!(receipt_order(0), Some(1));
    assert_eq!(receipt_order(LARGEST - 1), Some(LARGEST));
    assert_eq!(receipt_order(LARGEST), None);
    assert_eq!(receipt_order(u64::MAX), None);
}

#[test]
fn a_receipt_follows_its_message_and_names_the_earlier_revision() {
    assert_eq!(
        receipt_place(3, 9),
        Some(ReceiptPlace {
            after_order: 3,
            source_revision: 8
        })
    );
    assert_eq!(
        receipt_place(LARGEST, LARGEST + 1),
        Some(ReceiptPlace {
            after_order: i64::MAX,
            source_revision: i64::MAX
        })
    );
    assert_eq!(receipt_place(3, 0), None);
    assert_eq!(receipt_place(LARGEST + 1, 9), None);
    assert_eq!(receipt_place(3, LARGEST + 2), None);
}

#[test]
fn an_uncertain_commit_is_never_repeated() {
    let driver = |transient, duplicate| {
        next_attempt(AttemptEnd::Driver {
            transient,
            duplicate,
        })
    };
    assert_eq!(driver(true, false), NextAttempt::AfterYield);
    assert_eq!(driver(false, true), NextAttempt::AfterYield);
    assert_eq!(driver(false, false), NextAttempt::Unavailable);
    assert_eq!(next_attempt(AttemptEnd::CommitAborted), NextAttempt::AtOnce);
    assert_eq!(
        next_attempt(AttemptEnd::CommitUncertain),
        NextAttempt::Unavailable
    );
}
