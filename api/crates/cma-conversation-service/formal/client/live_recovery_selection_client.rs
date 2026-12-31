use cma_conversation_service::live_recovery_selection::{
    reconnect_source, reconnect_target_matches, ConnectionEnd,
};

verus! {

pub fn check_reconnect_source() {
    let stale = reconnect_source(Some(false));
    assert(stale.is_none()); // checks reconnect_source_is with check_reconnect_source in live_recovery_selection::reconnect_selects_the_retained_writer
    let exact = reconnect_source(Some(true));
    assert(matches!(exact, Some(ConnectionEnd::Recorder)));
    let target_only = reconnect_source(None);
    assert(matches!(target_only, Some(ConnectionEnd::ReconnectRequest)));
}

pub fn check_reconnect_source_general(channel_matches: Option<bool>) {
    let result = reconnect_source(channel_matches);
    assert(result.is_none() == matches!(channel_matches, Some(false)));
    assert(matches!(result, Some(ConnectionEnd::Recorder)) == matches!(channel_matches, Some(true)));
    assert(matches!(result, Some(ConnectionEnd::ReconnectRequest)) == channel_matches.is_none());
}

pub fn check_reconnect_target_matches(expected: (&str, u64), retained: (&str, u64)) {
    proof { reveal_strlit("active"); reveal_strlit("retired"); }
    let wrong = reconnect_target_matches(("active", 3), ("active", 4));
    assert(!wrong); // checks reconnect_target_matches_rule with check_reconnect_target_matches in live_recovery_selection::reconnect_selects_the_retained_writer
    let foreign = reconnect_target_matches(("active", 3), ("retired", 3));
    assert(!foreign);
    let current = reconnect_target_matches(("active", 3), ("active", 3));
    assert(current);
    let result = reconnect_target_matches(expected, retained);
    assert(result ==> expected.0@ == retained.0@ && expected.1 == retained.1);
}

}
