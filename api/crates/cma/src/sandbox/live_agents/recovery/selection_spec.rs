verus! {

pub(super) open spec fn reconnect_source_is(channel_matches: Option<bool>, result: Option<ConnectionEnd>) -> bool {
    match result {
        Some(ConnectionEnd::Recorder) => matches!(channel_matches, Some(true)),
        Some(ConnectionEnd::ReconnectRequest) => channel_matches.is_none(),
        None => matches!(channel_matches, Some(false)),
    }
}

}

#[path = "selection_review_client.rs"]
mod selection_review_client;
