use cma_sandbox_ops::agent_worker::prepared_recording_rules::{
    prepared_recording_fence_matches, prepared_recording_unchanged, PreparedRecording,
};
use vstd::prelude::*;

verus! {

pub fn check_prepared_recording_fence_rule() {
    let row = PreparedRecording {
        agent: "agent", conversation: "conversation", generation: 5, fence: 7, nonce: 2,
        inserted: false,
    };
    let live = prepared_recording_fence_matches(&row, 7);
    let early = prepared_recording_fence_matches(&row, 6);
    let late = prepared_recording_fence_matches(&row, 8);
    assert(live && !early && !late); // checks prepared_recording_fence_rule with check_prepared_recording_fence_rule in prepared_connection::prepared_recording_requires_same_publication
}

pub fn check_prepared_recording_readback_rule() {
    let original = PreparedRecording {
        agent: "agent", conversation: "conversation", generation: 5, fence: 7, nonce: 2,
        inserted: false,
    };
    let later = PreparedRecording {
        agent: "agent", conversation: "conversation", generation: 5, fence: 7, nonce: 3,
        inserted: false,
    };
    let exact = prepared_recording_unchanged(&original, Some(original));
    let replaced = prepared_recording_unchanged(&original, Some(later));
    let absent = prepared_recording_unchanged(&original, None);
    assert(exact && !replaced && !absent); // checks prepared_recording_readback_rule with check_prepared_recording_readback_rule in prepared_connection::prepared_recording_requires_same_publication
}

}
