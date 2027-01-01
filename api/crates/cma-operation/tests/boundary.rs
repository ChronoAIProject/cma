use cma_operation::claim::{probe, select, Action, Incumbent, LivePolicy, Presence, Probe};

#[test]
fn probe_partitions_presence() {
    for (operation_present, first_claim, binding_matches, expected) in [
        (false, true, None, Probe::Start),
        (false, true, Some(true), Probe::Decline),
        (false, true, Some(false), Probe::Decline),
        (false, false, None, Probe::Decline),
        (false, false, Some(true), Probe::Decline),
        (false, false, Some(false), Probe::Decline),
        (true, true, None, Probe::Decode),
        (true, true, Some(true), Probe::Decode),
        (true, true, Some(false), Probe::Decline),
        (true, false, None, Probe::Decode),
        (true, false, Some(true), Probe::Decode),
        (true, false, Some(false), Probe::Decline),
    ] {
        let presence = Presence {
            operation_present,
            first_claim,
            binding_matches,
        };
        assert_eq!(probe(presence), expected, "{presence:?}");
    }
}

#[test]
fn select_partitions_incumbent_custody() {
    for (expected_kind, same_holder, now_ms, policy, expected) in [
        (true, true, 4999, LivePolicy::ResumeSame, Action::Resume),
        (true, true, 4999, LivePolicy::Decline, Action::Decline),
        (true, false, 4999, LivePolicy::ResumeSame, Action::Decline),
        (true, false, 4999, LivePolicy::Decline, Action::Decline),
        (true, true, 5000, LivePolicy::ResumeSame, Action::Reacquire),
        (true, true, 5000, LivePolicy::Decline, Action::Reacquire),
        (true, false, 5000, LivePolicy::Decline, Action::Transfer),
        (true, false, 5000, LivePolicy::ResumeSame, Action::Transfer),
        (true, false, 5001, LivePolicy::ResumeSame, Action::Transfer),
        (true, true, 5001, LivePolicy::Decline, Action::Reacquire),
        (false, true, 4999, LivePolicy::ResumeSame, Action::Decline),
        (false, true, 5000, LivePolicy::Decline, Action::Decline),
        (false, false, 5001, LivePolicy::ResumeSame, Action::Decline),
    ] {
        let incumbent = Incumbent {
            expected_kind,
            lease_until_ms: 5000,
            same_holder,
        };
        assert_eq!(
            select(incumbent, now_ms, policy),
            expected,
            "{incumbent:?} at {now_ms} with {policy:?}"
        );
    }
}

#[test]
fn select_compares_the_entire_signed_clock_range() {
    assert_eq!(
        select(
            Incumbent {
                expected_kind: true,
                lease_until_ms: i64::MAX,
                same_holder: true,
            },
            i64::MIN,
            LivePolicy::ResumeSame,
        ),
        Action::Resume
    );
    assert_eq!(
        select(
            Incumbent {
                expected_kind: true,
                lease_until_ms: i64::MIN,
                same_holder: false,
            },
            i64::MAX,
            LivePolicy::Decline,
        ),
        Action::Transfer
    );
}

mod outcome_cases;

mod attempt_cases;
