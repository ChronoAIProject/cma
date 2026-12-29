verus! {

pub open spec fn prompt_route_rule(
    session_event: bool,
    has_turn_identity: bool,
    bound_matches: Option<bool>,
    awaiting_start: bool,
    overflowed: bool,
    result: PromptRoute,
) -> bool {
    let forward = session_event || (has_turn_identity && bound_matches == Some(true));
    let buffer = !session_event && has_turn_identity && bound_matches.is_none() && awaiting_start && !overflowed;
    (result == PromptRoute::Forward <==> forward)
        && (result == PromptRoute::Buffer <==> buffer)
        && (result == PromptRoute::Drop <==> !(forward || buffer))
}

pub open spec fn buffered_frame_rule(count: int, buffered: int, frame: int, result: bool) -> bool {
    result == (count < 128 && (frame == 0 || buffered + frame <= 1048576))
}

}
