#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prompt_routing_spec.rs");

pub const SESSION_METHODS: &[&str] = &[
    "account/rateLimits/updated",
    "configWarning",
    "deprecationNotice",
    "fuzzyFileSearch/sessionCompleted",
    "fuzzyFileSearch/sessionUpdated",
    "serverRequest/resolved",
    "thread/archived",
    "thread/closed",
    "thread/goal/cleared",
    "thread/goal/updated",
    "thread/name/updated",
    "thread/settings/updated",
    "thread/status/changed",
    "thread/unarchived",
    "warning",
];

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

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observed_prompt_route_rule(method, methods@, thread, turn, bound, awaiting, overflowed, result),
))]
#[allow(
    clippy::manual_contains,
    reason = "Verus checks the exact iterator predicate"
)]
pub fn route_observed_prompt(
    method: &str,
    methods: &[&str],
    thread: Option<&str>,
    turn: Option<&str>,
    bound: Option<(&str, &str)>,
    awaiting: bool,
    overflowed: bool,
) -> PromptRoute {
    let session = turn.is_none()
        && methods.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == ((*name)@ == method@)))]
            |name: &&str| *name == method,
        );
    let bound_matches = match bound {
        Some(binding) => Some(matches_bound_turn((thread, turn), binding)),
        None => None,
    };
    route_prompt_frame(
        session,
        thread.is_some() && turn.is_some(),
        bound_matches,
        awaiting,
        overflowed,
    )
}

/// Count the method and any successfully serialized parameters.
/// The bridge supplies byte lengths of a `String` and a `Vec<u8>`, whose
/// allocations are individually bounded by `isize::MAX` bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires
    method_bytes <= isize::MAX as usize,
    params_bytes.is_some() ==> params_bytes->Some_0 <= isize::MAX as usize,
    ensures prompt_frame_size_rule(params_bytes, method_bytes, result)
))]
pub fn prompt_frame_size(params_bytes: Option<usize>, method_bytes: usize) -> usize {
    params_bytes.unwrap_or(0) + method_bytes
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BufferedPrompt<T> {
    pub frames: Vec<T>,
    pub bytes: PromptBufferBytes,
    pub overflowed: bool,
}

/// Admit the next pending notification or discard the queue and latch overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures prompt_push_rule(&pending, frame_bytes, frame, &next)))]
pub fn push_prompt_frame<T>(
    mut pending: BufferedPrompt<T>,
    frame_bytes: usize,
    frame: T,
) -> BufferedPrompt<T> {
    if let Some(bytes) = pending.bytes.admit_frame(pending.frames.len(), frame_bytes) {
        pending.frames.push(frame);
        pending.bytes = bytes;
    } else {
        pending.frames.clear();
        pending.bytes = PromptBufferBytes::empty();
        pending.overflowed = true;
    }
    pending
}
