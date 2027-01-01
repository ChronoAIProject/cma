use cma_conversation_service::public_streams::{bounded_limit, charge_stream, continue_frames};

verus! {

pub fn check_bounded_limit(limit: usize) {
    let actual = bounded_limit(limit);
    let disabled = bounded_limit(0);
    let one = bounded_limit(1);
    assert(!disabled && one && (actual <==> limit != 0)); // checks bounded_limit_rule with check_bounded_limit in public_streams_boundaries
}

pub fn check_charge_stream(method: &str, template: Option<&str>) {
    let actual = charge_stream(method, template);
    proof { reveal_strlit("GET"); reveal_strlit("HEAD"); reveal_strlit("POST");
        reveal_strlit("/api/v1/agui/run");
        reveal_strlit("/api/v1/agui/events");
        reveal_strlit("/api/v1/agui/launches/{id}/events");
        reveal_strlit("/api/v2/agents/{agent_id}/events");
        reveal_strlit("/api/v2/responses/{response_id}/events");
    }
    let events = charge_stream("HEAD", Some("/api/v1/agui/events"));
    let send = charge_stream("POST", Some("/api/v1/agui/run"));
    let missing = charge_stream("GET", None);
    let wrong = charge_stream("GET", Some("/api/v1/agui/run"));
    assert(events && send && !missing && !wrong && (actual ==> template is Some && (method@ == "HEAD"@ || method@ == "GET"@ || method@ == "POST"@))); // checks charge_stream_rule with check_charge_stream in public_streams_boundaries
}

pub fn check_continue_frames(success: bool, state: u64) {
    let actual = continue_frames(success, state);
    let data = continue_frames(true, 9u64);
    let failed = continue_frames(false, 9u64);
    assert(data == Some(9u64) && failed is None && (actual is Some <==> success) && (success ==> actual == Some(state))); // checks continue_frames_rule with check_continue_frames in public_streams_boundaries
}

pub fn check_retained_frame(frame: Option<Result<u64, u8>>, state: u64) {
    use cma_conversation_service::public_streams::retained_frame;

    let refused = retained_frame(Some(Err::<u64, u8>(3)), 9u64);
    assert(refused == Some((Err(3u8), None))); // checks retained_frame_rule with check_retained_frame in public_stream_frame_keeps_original_item_and_permit
    let forwarded = retained_frame(Some(Ok::<u64, u8>(4)), 9u64);
    assert(forwarded == Some((Ok(4u64), Some(9u64))));
    let end = retained_frame(None::<Result<u64, u8>>, 9u64);
    assert(end is None);
    let checked = retained_frame(frame, state);
    assert(checked is None <==> frame is None);
    if let Some((item, remaining)) = checked {
        assert(frame == Some(item) && (remaining is Some <==> item is Ok));
        assert(item is Ok ==> remaining == Some(state));
    }
}

}
