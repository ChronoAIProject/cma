use cma_core_store::admission_retry::rules::{
    admission_start, admission_step, admission_wake, AdmissionStep,
};

#[test]
fn a_new_admission_has_five_seconds_and_no_attempt() {
    let start = admission_start();
    assert_eq!((start.attempt, start.budget_millis), (0, 5_000));
}

#[test]
fn a_retry_waits_for_its_delay_but_never_past_the_deadline() {
    let first = AdmissionStep::First { attempt: 1 };
    let wait = |nanos| AdmissionStep::Wait { nanos };
    for (attempt, remaining, expected) in [
        (0, 0, first),
        (0, 1, first),
        (1, 0, AdmissionStep::Stop),
        (1, 1, wait(1)),
        (1, 4_999_999, wait(4_999_999)),
        (1, 5_000_000, wait(5_000_000)),
        (1, u128::MAX, wait(5_000_000)),
        (5, 79_999_999, wait(79_999_999)),
        (u32::MAX, 5_000_000_000, wait(80_000_000)),
    ] {
        let step = admission_step(attempt, 0, remaining);
        assert_eq!(step, expected, "{attempt} {remaining}");
    }
}

#[test]
fn a_finished_wait_counts_one_attempt_and_checks_the_deadline() {
    for (attempt, remaining, next, open) in [
        (1, 0, 2, false),
        (1, 1, 2, true),
        (u32::MAX, u128::MAX, u32::MAX, true),
    ] {
        let wake = admission_wake(attempt, remaining);
        assert_eq!((wake.attempt, wake.open), (next, open));
    }
}
