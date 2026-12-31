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

#[cfg_attr(verus_keep_ghost, verus_spec(result => requires buffered <= 1_048_576, ensures buffered_frame_rule(count as int, buffered as int, frame as int, result)))]
pub fn buffered_frame_fits(count: usize, buffered: usize, frame: usize) -> bool {
    count < 128 && frame <= (1024_usize * 1024).saturating_sub(buffered)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_identity_rule(observed, bound, result)))]
pub fn matches_bound_turn(observed: (Option<&str>, Option<&str>), bound: (&str, &str)) -> bool {
    matches!(observed, (Some(thread), Some(turn)) if thread == bound.0 && turn == bound.1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PromptBufferBytes(usize);

impl PromptBufferBytes {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures empty_prompt_buffer_rule(&result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn empty() -> Self {
        Self(0)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures buffer_admission_rule(buffer_bytes(&self), count, frame, result)))]
    pub fn admit_frame(self, count: usize, frame: usize) -> Option<Self> {
        #[cfg(verus_keep_ghost)]
        proof! { use_type_invariant(&self); }
        if buffered_frame_fits(count, self.0, frame) {
            Some(Self(self.0 + frame))
        } else {
            None
        }
    }
}
