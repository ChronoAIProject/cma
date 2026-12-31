use cma_conversation_domain::{
    forgotten_resource, next_log_sequence, observe_log_sequence, Sequences,
};

#[test]
fn next_log_sequence_advances_the_highest_value_until_saturation() {
    assert_eq!(next_log_sequence(0, 0), 1);
    assert_eq!(next_log_sequence(3, 8), 9);
    assert_eq!(next_log_sequence(8, 3), 9);
    assert_eq!(next_log_sequence(u64::MAX - 1, 0), u64::MAX);
    assert_eq!(next_log_sequence(0, u64::MAX), u64::MAX);
    assert_eq!(next_log_sequence(u64::MAX, 0), u64::MAX);

    let sequences = Sequences::default();
    assert_eq!(sequences.next("capped", u64::MAX), u64::MAX);
    assert_eq!(sequences.next("capped", 0), u64::MAX);
    assert_eq!(sequences.next("other", 0), 1);
    sequences.forget("capped");
    assert_eq!(sequences.next("capped", 0), 1);
}

#[test]
fn log_sequence_observation_preserves_the_highest_value() {
    assert_eq!(observe_log_sequence(3, 8), 8);
    assert_eq!(observe_log_sequence(8, 3), 8);
    assert_eq!(observe_log_sequence(8, 8), 8);
    assert_eq!(observe_log_sequence(0, u64::MAX), u64::MAX);

    let sequences = Sequences::default();
    assert_eq!(sequences.next("conversation", 3), 4);
    assert_eq!(sequences.observe("conversation", 2), 4);
    assert_eq!(sequences.observe("conversation", 8), 8);
    assert_eq!(sequences.next("conversation", 3), 9);
}

#[test]
fn forget_preserves_other_resource_reservations() {
    let sequences = Sequences::default();
    assert_eq!(forgotten_resource("a"), "a");
    assert_eq!(forgotten_resource("b"), "b");
    assert_eq!(sequences.next("a", 4), 5);
    assert_eq!(sequences.next("b", 9), 10);
    sequences.forget("a");
    assert_eq!(sequences.next("a", 0), 1);
    assert_eq!(sequences.next("b", 0), 11);
}
