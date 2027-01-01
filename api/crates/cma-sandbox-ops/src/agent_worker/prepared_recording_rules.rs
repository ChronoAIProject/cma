#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_recording_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedRecording<'a> {
    pub agent: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
    pub fence: u64,
    pub nonce: u64,
    pub inserted: bool,
}

/// Rule — A published recording can be reused only at the Store's exact fence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_recording_fence_rule(published, expected, allowed)))]
pub fn prepared_recording_fence_matches(published: &PreparedRecording<'_>, expected: u64) -> bool {
    published.fence == expected
}

/// Rule — The second registry observation must still name the original recording, including its nonce.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_recording_readback_rule(original, observed, allowed)))]
pub fn prepared_recording_unchanged(
    original: &PreparedRecording<'_>,
    observed: Option<PreparedRecording<'_>>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    original.agent == observed.agent
        && original.conversation == observed.conversation
        && original.generation == observed.generation
        && original.fence == observed.fence
        && original.nonce == observed.nonce
        && original.inserted == observed.inserted
}
