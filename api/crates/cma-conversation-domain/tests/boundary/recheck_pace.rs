use cma_conversation_domain::recheck_pace::{
    before_queue_deadline, message_recheck_seconds, recheck_cooldown,
};

#[test]
fn a_fresh_message_is_rechecked_sooner() {
    for (now, expected) in [
        (99, None),
        (100, Some(1)),
        (129, Some(1)),
        (130, Some(5)),
        (219, Some(5)),
        (220, None),
        (u64::MAX, None),
    ] {
        assert_eq!(
            message_recheck_seconds(Some(now), Some(100), true),
            expected
        );
        assert_eq!(message_recheck_seconds(Some(now), Some(100), false), None);
    }
    assert_eq!(message_recheck_seconds(None, Some(100), true), None);
    assert_eq!(message_recheck_seconds(Some(100), None, true), None);

    assert!(before_queue_deadline(Some(4), Some(5)));
    assert!(!before_queue_deadline(Some(5), Some(5)));
    assert!(!before_queue_deadline(None, Some(5)));
    assert!(!before_queue_deadline(Some(4), None));
}

#[test]
fn a_cooldown_stays_within_the_queue_deadline() {
    for interrupt in [false, true] {
        assert_eq!(recheck_cooldown(interrupt, 15, 60, 1), 15);
        assert_eq!(recheck_cooldown(interrupt, 15, 0, 1), 0);
    }
    assert_eq!(recheck_cooldown(false, 15, 9, 1), 9);
    assert_eq!(recheck_cooldown(true, 15, 9, 1), 1);
    assert_eq!(recheck_cooldown(false, 15, 15, 1), 15);
    assert_eq!(recheck_cooldown(true, 15, 15, 1), 1);
    assert_eq!(recheck_cooldown(true, 15, 1, 2), 1);
}
