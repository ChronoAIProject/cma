use cma_sandbox_adapter::retained_output_identity::{
    acknowledged_output_progress, retained_output_position_allowed, session_id_refusal, SessionIdCheck,
};
use vstd::prelude::*;

verus! {

pub fn check_scoped_session_id(id: SessionIdCheck<'_>, session: &str) {
    let result = session_id_refusal(id, session);
    let ghost accepted = match id {
        SessionIdCheck::String(actual) => actual@ == session@,
        _ => false,
    };
    assert((result is None) == accepted); // checks session_id_refusal_rule with check_scoped_session_id in retained_output_identity_keeps_distinct_refusals
    assert(match id {
        SessionIdCheck::Missing => result is Some && result->Some_0@ == "missing"@,
        SessionIdCheck::NonString => result is Some && result->Some_0@ == "not_string"@,
        SessionIdCheck::String(actual) => actual@ == session@
            || (result is Some && result->Some_0@ == "different"@),
    });
}

fn check_refusal_labels() {
    let missing = session_id_refusal(SessionIdCheck::Missing, "active");
    let non_string = session_id_refusal(SessionIdCheck::NonString, "active");
    let different = session_id_refusal(SessionIdCheck::String("earlier"), "active");
    let matching = session_id_refusal(SessionIdCheck::String("active"), "active");
    proof {
        reveal_strlit("earlier");
        reveal_strlit("active");
    }
    assert(missing is Some && missing->Some_0@ == "missing"@);
    assert(non_string is Some && non_string->Some_0@ == "not_string"@);
    assert(different is Some && different->Some_0@ == "different"@);
    assert(matching is None);
}

pub fn check_retained_output_position(stream: u128, expected: u128, cursor: u64, previous: Option<u64>) {
    let admitted = retained_output_position_allowed(stream, expected, cursor, previous);
    if admitted {
        assert(stream == expected && cursor != 0);
        if let Some(old) = previous {
            assert(cursor as int == old as int + 1); // checks retained_output_position_rule with check_retained_output_position in retained_output_position_checks_stream_and_cursor
        }
    }
    let first = retained_output_position_allowed(2, 2, 7, None);
    let successor = retained_output_position_allowed(2, 2, 7, Some(6));
    let gap = retained_output_position_allowed(2, 2, 8, Some(6));
    let repeated = retained_output_position_allowed(2, 2, 6, Some(6));
    let foreign = retained_output_position_allowed(2, 3, 7, Some(6));
    let zero = retained_output_position_allowed(2, 2, 0, None);
    let final_cursor = retained_output_position_allowed(2, 2, u64::MAX, Some(u64::MAX - 1));
    let overflow = retained_output_position_allowed(2, 2, 1, Some(u64::MAX));
    assert(first && successor && !gap && !repeated && !foreign && !zero);
    assert(final_cursor && !overflow);
}

pub fn check_acknowledged_output_progress(current: u64, receipt: u64) {
    if let Some(next) = acknowledged_output_progress(current, receipt) {
        assert(next == receipt); // checks acknowledged_output_progress_rule with check_acknowledged_output_progress in retained_output_acknowledgement_never_moves_progress_backwards
        assert(next > current);
    }
    let repeated = acknowledged_output_progress(3, 3);
    let older = acknowledged_output_progress(3, 2);
    let newer = acknowledged_output_progress(3, 8);
    let final_cursor = acknowledged_output_progress(3, u64::MAX);
    assert(repeated is None && older is None);
    assert(newer == Some(8) && final_cursor == Some(u64::MAX));
}

}
