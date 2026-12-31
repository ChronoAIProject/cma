use cma_operation_runner::drain_episode::{drain_completion_label, drain_deadline, DrainDeadline};

#[test]
fn uses_the_exact_earlier_drain_deadline() {
    for (span, expected) in [
        (i128::MIN, DrainDeadline::Process),
        (-1, DrainDeadline::Process),
        (4_000_000_000, DrainDeadline::Process),
        (23_000_000_000, DrainDeadline::Process),
        (23_000_000_001, DrainDeadline::EpisodeCap),
        (i128::MAX, DrainDeadline::EpisodeCap),
    ] {
        assert_eq!(drain_deadline(span), expected);
    }
}

#[test]
fn labels_follow_the_observed_completion() {
    assert_eq!(drain_completion_label(&Ok::<_, &str>(17)), "complete");
    assert_eq!(drain_completion_label(&Err::<u8, _>("driver error")), "incomplete");
}
