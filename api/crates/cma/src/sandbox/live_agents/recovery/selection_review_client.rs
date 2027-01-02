use super::*;

verus! {

#[allow(dead_code)]
fn check_reconnect_source_general(channel_matches: Option<bool>) {
    let result = reconnect_source(channel_matches);
    assert((result.is_none() == matches!(channel_matches, Some(false))) && (matches!(result, Some(ConnectionEnd::Recorder)) == matches!(channel_matches, Some(true))) && (matches!(result, Some(ConnectionEnd::ReconnectRequest)) == channel_matches.is_none())); // checks reconnect_source_is with check_reconnect_source_general in reconnect_disposition_fences_a_stale_writer
}

}
