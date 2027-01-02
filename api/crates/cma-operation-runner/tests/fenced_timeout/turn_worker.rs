use cma_operation_runner::fenced_timeout::turn_worker_rules::*;
use std::time::Duration;

#[test]
fn only_a_message_with_a_due_owner_reads_the_cooldown() {
    let owner = 17;
    for (owner, message) in [(None, true), (Some(&owner), false), (None, false)] {
        assert_eq!(turn_prompt_cooldown(owner, message, |_| panic!(), || 1), None);
    }
    assert_eq!(turn_prompt_cooldown(Some(&owner), true, |_| true, || -> u64 { panic!() }), None);
    assert_eq!(turn_prompt_cooldown(Some(&owner), true, |actual| {
        assert_eq!(*actual, 17);
        false
    }, || Duration::ZERO), Some(Duration::ZERO));
    let delay = Duration::from_millis(137);
    assert_eq!(turn_prompt_cooldown(Some(&owner), true, |_| false, || delay), Some(delay));
}

#[test]
fn urgent_and_channel_messages_skip_the_age_read() {
    let fast = Duration::from_millis(250);
    for (actor, source, priority) in [(true, true, 1), (false, false, 0), (true, false, 0)] {
        assert_eq!(turn_prepare_delay(actor, source, priority, fast, || panic!()), fast);
    }
    for (actor, source) in [(false, false), (false, true), (true, false)] {
        for normal in [1, 5, 15] {
            let delay = Duration::from_secs(normal);
            assert_eq!(turn_prepare_delay(actor, source, 1, fast, || delay), delay);
        }
    }
}
