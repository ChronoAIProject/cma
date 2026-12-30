verus! {

pub(super) open spec fn reconnect_source_is(channel_matches: Option<bool>, result: Option<ConnectionEnd>) -> bool {
    match result {
        Some(ConnectionEnd::Recorder) => matches!(channel_matches, Some(true)),
        Some(ConnectionEnd::ReconnectRequest) => channel_matches.is_none(),
        None => matches!(channel_matches, Some(false)),
    }
}

#[allow(dead_code)]
fn check_reconnect_source() {
    let stale = reconnect_source(Some(false));
    assert(stale.is_none());
    let exact = reconnect_source(Some(true));
    assert(matches!(exact, Some(ConnectionEnd::Recorder)));
    let target_only = reconnect_source(None);
    assert(matches!(target_only, Some(ConnectionEnd::ReconnectRequest)));
}

#[allow(dead_code)]
fn check_reconnect_source_general(channel_matches: Option<bool>) {
    let result = reconnect_source(channel_matches);
    assert(result.is_none() == matches!(channel_matches, Some(false)));
    assert(matches!(result, Some(ConnectionEnd::Recorder)) == matches!(channel_matches, Some(true)));
    assert(matches!(result, Some(ConnectionEnd::ReconnectRequest)) == channel_matches.is_none());
}

}
