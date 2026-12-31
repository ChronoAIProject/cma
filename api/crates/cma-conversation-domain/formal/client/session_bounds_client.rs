use cma_conversation_domain::recheck_pace::{before_queue_deadline, message_recheck_seconds, recheck_cooldown};
use cma_conversation_domain::replay_bounds::{
    log_page_next, replay_is_complete, replay_row_count, replay_row_fits, replay_suffix_start, replay_turn_start,
    valid_replay_limit,
};
use cma_conversation_domain::source_cache::{cacheable_page, evicts_cached_page};
use cma_conversation_domain::turn_custody::{
    blocks_stale_turn, is_unconfirmed_message, stops_turn, TurnOperation,
};

verus! {

pub fn check_replay_limit() {
    let none = valid_replay_limit(0);
    let one = valid_replay_limit(1);
    let most = valid_replay_limit(200);
    let more = valid_replay_limit(201);
    assert(!none && one && most && !more); // checks replay_limit_rule with check_replay_limit in replay_bounds::a_replay_reads_a_bounded_interval_up_to_the_head
}

pub fn check_replay_count() {
    let short = replay_row_count(4, 7, 9, 200);
    let full = replay_row_count(4, 9, 9, 2);
    let empty = replay_row_count(9, 9, 9, 200);
    let reversed = replay_row_count(8, 7, 9, 200);
    let ahead = replay_row_count(4, 10, 9, 200);
    assert(short == Some(3u16) && full == Some(2u16) && empty == Some(0u16) && reversed is None && ahead is None); // checks replay_count_rule with check_replay_count in replay_bounds::a_replay_reads_a_bounded_interval_up_to_the_head
}

pub fn check_replay_suffix() {
    let middle = replay_suffix_start(9, 4);
    let start = replay_suffix_start(3, 4);
    assert(middle == 5 && start == 0); // checks replay_suffix_rule with check_replay_suffix in replay_bounds::a_replay_reads_a_bounded_interval_up_to_the_head
}

pub fn check_replay_complete() {
    let first = replay_is_complete(0, 3, 3);
    let later = replay_is_complete(4, 3, 4);
    let missing = replay_is_complete(4, 3, 3);
    let extra = replay_is_complete(0, 3, 4);
    assert(first && later && !missing && !extra); // checks replay_complete_rule with check_replay_complete in replay_bounds::a_complete_replay_includes_the_row_before_it
}

pub fn check_replay_bytes() {
    let exact = replay_row_fits(4_194_303, 1);
    let over = replay_row_fits(4_194_304, 1);
    let huge = replay_row_fits(1, usize::MAX);
    assert(exact && !over && !huge); // checks replay_bytes_rule with check_replay_bytes in replay_bounds::replayed_rows_share_one_byte_limit
}

pub fn check_log_page_next() {
    let before_head = log_page_next(Some(5), 2, 9, 200);
    let full = log_page_next(Some(9), 2, 9, 2);
    let done = log_page_next(Some(9), 2, 9, 200);
    let empty = log_page_next(None, 0, 9, 200);
    assert(before_head == Some(5u64) && full == Some(9u64) && done is None && empty is None); // checks log_page_next_rule with check_log_page_next in replay_bounds::a_log_page_continues_until_the_head
}

pub fn check_replay_turn_start() {
    let first = replay_turn_start(1, 9);
    let last = replay_turn_start(9, 9);
    let none = replay_turn_start(0, 9);
    let ahead = replay_turn_start(10, 9);
    assert(first == Some(0u64) && last == Some(8u64) && none is None && ahead is None); // checks replay_turn_start_rule with check_replay_turn_start in replay_bounds::the_active_turn_is_read_from_the_row_before_it
}

pub fn check_cache_eviction() {
    let room = evicts_cached_page(67_108_863, 1, 255);
    let bytes = evicts_cached_page(67_108_864, 1, 255);
    let places = evicts_cached_page(0, 1, 256);
    let huge = evicts_cached_page(0, usize::MAX, 0);
    assert(!room && bytes && places && huge); // checks cache_eviction_rule with check_cache_eviction in source_cache::kept_pages_stay_within_both_limits
}

pub fn check_cacheable_page() {
    let exact = cacheable_page(4_194_304, 201);
    let bytes = cacheable_page(4_194_305, 201);
    let rows = cacheable_page(4_194_304, 202);
    assert(exact && !bytes && !rows); // checks cacheable_page_rule with check_cacheable_page in source_cache::kept_pages_stay_within_both_limits
}

pub fn check_message_recheck() {
    let fresh = message_recheck_seconds(Some(129), Some(100), true);
    let recent = message_recheck_seconds(Some(130), Some(100), true);
    let old = message_recheck_seconds(Some(220), Some(100), true);
    let future = message_recheck_seconds(Some(99), Some(100), true);
    let ended = message_recheck_seconds(Some(100), Some(100), false);
    let undated = message_recheck_seconds(None, Some(100), true);
    assert(fresh == Some(1u64) && recent == Some(5u64) && old is None && future is None && ended is None && undated is None); // checks message_recheck_rule with check_message_recheck in recheck_pace::a_fresh_message_is_rechecked_sooner
}

pub fn check_queue_deadline() {
    let waiting = before_queue_deadline(Some(4), Some(5));
    let ended = before_queue_deadline(Some(5), Some(5));
    let unknown = before_queue_deadline(None, Some(5));
    let undated = before_queue_deadline(Some(4), None);
    assert(waiting && !ended && !unknown && !undated); // checks queue_deadline_rule with check_queue_deadline in recheck_pace::a_fresh_message_is_rechecked_sooner
}

pub fn check_recheck_cooldown() {
    let normal = recheck_cooldown(false, 15, 60, 1);
    let clamped = recheck_cooldown(false, 15, 9, 1);
    let control = recheck_cooldown(true, 15, 9, 1);
    let early_control = recheck_cooldown(true, 15, 60, 1);
    let last_control = recheck_cooldown(true, 15, 0, 1);
    assert(normal == 15 && clamped == 9 && control == 1 && early_control == 15 && last_control == 0); // checks recheck_cooldown_rule with check_recheck_cooldown in recheck_pace::a_cooldown_stays_within_the_queue_deadline
}

pub fn check_stale_operation() {
    let message = TurnOperation { sequence: 6, turn: 7, generation: 2 };
    let control = TurnOperation { sequence: 9, ..message };
    let earlier = TurnOperation { sequence: 5, ..message };
    let other_turn = TurnOperation { turn: 8, ..control };
    let own = blocks_stale_turn(message, message, true, false);
    let settled = blocks_stale_turn(control, message, false, true);
    let same_control = blocks_stale_turn(message, message, false, true);
    let pending = blocks_stale_turn(control, message, false, false);
    let before = blocks_stale_turn(earlier, message, true, true);
    let foreign = blocks_stale_turn(other_turn, message, false, true);
    assert(!own && !settled && same_control && pending && before && foreign); // checks stale_operation_rule with check_stale_operation in turn_custody::only_the_message_or_a_settled_control_keeps_a_stale_turn_open
}

pub fn check_unconfirmed_message() {
    let message = TurnOperation { sequence: 6, turn: 7, generation: 2 };
    let replaced = TurnOperation { generation: 3, ..message };
    let exact = is_unconfirmed_message(message, message, true);
    let confirmed = is_unconfirmed_message(message, message, false);
    let other = is_unconfirmed_message(replaced, message, true);
    assert(exact && !confirmed && !other); // checks unconfirmed_message_rule with check_unconfirmed_message in turn_custody::only_the_exact_message_is_unconfirmed
}

pub fn check_confirmed_stop() {
    let message = TurnOperation { sequence: 6, turn: 7, generation: 2 };
    let later = TurnOperation { sequence: 9, ..message };
    let other_turn = TurnOperation { turn: 8, ..later };
    let exact = stops_turn(later, message, true);
    let unconfirmed = stops_turn(later, message, false);
    let same = stops_turn(message, message, true);
    let foreign = stops_turn(other_turn, message, true);
    assert(exact && !unconfirmed && !same && !foreign); // checks confirmed_stop_rule with check_confirmed_stop in turn_custody::a_stop_follows_the_message_of_its_turn
}

}
