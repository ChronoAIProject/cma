#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prompt_routing_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptRoute {
    Forward,
    Drop,
    Buffer,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prompt_route_rule(session_event, has_turn_identity, bound_matches, awaiting_start, overflowed, result)))]
pub fn route_prompt_frame(
    session_event: bool,
    has_turn_identity: bool,
    bound_matches: Option<bool>,
    awaiting_start: bool,
    overflowed: bool,
) -> PromptRoute {
    if session_event {
        return PromptRoute::Forward;
    }
    if !has_turn_identity {
        return PromptRoute::Drop;
    }
    match bound_matches {
        Some(true) => PromptRoute::Forward,
        Some(false) => PromptRoute::Drop,
        None if awaiting_start && !overflowed => PromptRoute::Buffer,
        None => PromptRoute::Drop,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures buffered_frame_rule(count as int, buffered as int, frame as int, result)))]
pub fn buffered_frame_fits(count: usize, buffered: usize, frame: usize) -> bool {
    count < 128 && frame <= (1024_usize * 1024).saturating_sub(buffered)
}
