use layer2_core::sandbox::store::pause_logs::{pause_log_append, pause_log_order};

verus! {

pub fn check_pause_log_order(interrupted: Option<u8>, first_message: Option<u8>, status: u8) {
    let observed = pause_log_order(interrupted, first_message, status);
    assert(observed@.len() == 1
        + (if interrupted is Some { 1int } else { 0int })
        + (if first_message is Some { 1int } else { 0int }));
    assert(observed@[observed@.len() - 1] == status);
    let exact = pause_log_order::<u8>(Some(5), Some(7), 8);
    assert(exact@ == seq![5u8, 7u8, 8u8]); // checks pause_log_order_result with check_pause_log_order in pause_log_order_keeps_optional_events_before_status
    let without_interrupt = pause_log_order::<u8>(None, Some(7), 8);
    assert(without_interrupt@ == seq![7u8, 8u8]);
    let without_first_message = pause_log_order::<u8>(Some(5), None, 8);
    assert(without_first_message@ == seq![5u8, 8u8]);
    let status_only = pause_log_order::<u8>(None, None, 8);
    assert(status_only@ == seq![8u8]);
}

pub fn check_pause_log_append(stored: u64, events: &[u8]) {
    let any = pause_log_append(stored, events);
    proof {
        if any is Some {
            assert(any->Some_0.last_sequence as int == stored as int + events@.len());
            assert(any->Some_0.entries@.len() == events@.len());
        } else {
            assert(stored as int + events@.len() > u64::MAX as int);
        }
    }
    let exact = pause_log_append(6, &[5u8, 7u8, 8u8]);
    assert(exact is Some && exact->Some_0.last_sequence == 9); // checks pause_log_append_result with check_pause_log_append in pause_log_append_keeps_event_order_and_refuses_overflow
    assert(exact->Some_0.entries@[0].sequence == 7 && *exact->Some_0.entries@[0].event == 5);
    assert(exact->Some_0.entries@[1].sequence == 8 && *exact->Some_0.entries@[1].event == 7);
    assert(exact->Some_0.entries@[2].sequence == 9 && *exact->Some_0.entries@[2].event == 8);
    let overflow = pause_log_append(u64::MAX - 1, &[1u8, 2u8]);
    assert(overflow is None);
}

} // verus!
