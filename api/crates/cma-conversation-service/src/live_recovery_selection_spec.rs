verus! {

pub open spec fn reconnect_source_is(channel_matches: Option<bool>, result: Option<ConnectionEnd>) -> bool {
    match result {
        Some(ConnectionEnd::Recorder) => matches!(channel_matches, Some(true)),
        Some(ConnectionEnd::ReconnectRequest) => channel_matches.is_none(),
        None => matches!(channel_matches, Some(false)),
    }
}

pub open spec fn reconnect_target_matches_rule(
    expected: (&str, u64),
    retained: (&str, u64),
    result: bool,
) -> bool {
    result <==> (expected.0@, expected.1) == (retained.0@, retained.1)
}

}
