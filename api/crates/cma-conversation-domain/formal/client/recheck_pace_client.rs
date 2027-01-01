use cma_conversation_domain::recheck_pace::{before_queue_deadline, message_recheck_seconds, recheck_cooldown};
use vstd::prelude::*;

verus! {

pub fn check_message_recheck() {
    let fresh = message_recheck_seconds(Some(129), Some(100), true);
    let recent = message_recheck_seconds(Some(130), Some(100), true);
    let old = message_recheck_seconds(Some(220), Some(100), true);
    let future = message_recheck_seconds(Some(99), Some(100), true);
    let ended = message_recheck_seconds(Some(100), Some(100), false);
    let undated = message_recheck_seconds(None, Some(100), true);
    assert(fresh == Some(1u64) && recent == Some(5u64) && old is None && future is None && ended is None && undated is None); // checks message_recheck_rule with recheck_pace_client::check_message_recheck in recheck_pace::a_fresh_message_is_rechecked_sooner
}

pub fn check_queue_deadline() {
    let waiting = before_queue_deadline(Some(4), Some(5));
    let ended = before_queue_deadline(Some(5), Some(5));
    let unknown = before_queue_deadline(None, Some(5));
    let undated = before_queue_deadline(Some(4), None);
    assert(waiting && !ended && !unknown && !undated); // checks queue_deadline_rule with recheck_pace_client::check_queue_deadline in recheck_pace::a_fresh_message_is_rechecked_sooner
}

pub fn check_recheck_cooldown() {
    let normal = recheck_cooldown(false, 15, 60, 1);
    let clamped = recheck_cooldown(false, 15, 9, 1);
    let control = recheck_cooldown(true, 15, 9, 1);
    let early_control = recheck_cooldown(true, 15, 60, 1);
    let last_control = recheck_cooldown(true, 15, 0, 1);
    assert(normal == 15 && clamped == 9 && control == 1 && early_control == 15 && last_control == 0); // checks recheck_cooldown_rule with recheck_pace_client::check_recheck_cooldown in recheck_pace::a_cooldown_stays_within_the_queue_deadline
}

}
