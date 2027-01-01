//! Decide whether a later Agent record continues the captured one.
use crate::capture_replay::{accepts_captured_rows, keeps_output_head, CaptureHead};
use crate::capture_window::{
    permits_capture_window, permits_captured_batch, permits_captured_turn,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_advance_spec.rs");

/// Which lineage fields are equal in both Agent records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CaptureLineage {
    pub agent: bool,
    pub owner: bool,
    pub sandbox: bool,
    pub workspace: bool,
    pub worktree: bool,
    pub creation_key: bool,
    pub creation_fingerprint: bool,
    pub created_at: bool,
    pub creation_worktree: bool,
    pub origin: bool,
    pub capabilities: bool,
    pub profile: bool,
    pub deletion: bool,
    pub conversation: bool,
    pub generation: bool,
}

/// Whether the captured record names its conversation and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CaptureBinding {
    pub conversation: bool,
    pub generation: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedBatch {
    Refused,
    SameHead,
    Replay,
}

// Rule — A record stays on the captured lineage only while all fifteen identity fields are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures capture_lineage_rule(same, kept)))]
pub fn keeps_capture_lineage(same: CaptureLineage) -> bool {
    same.agent
        && same.owner
        && same.sandbox
        && same.workspace
        && same.worktree
        && same.creation_key
        && same.creation_fingerprint
        && same.created_at
        && same.creation_worktree
        && same.origin
        && same.capabilities
        && same.profile
        && same.deletion
        && same.conversation
        && same.generation
}

// Rule — The output head is the same for the identical record, or for a later revision on the same head and lineage with a valid conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires same_output_head_has_one_answer(identical, before, after, updated_at, lineage, valid),
    ensures same_output_head_rule(identical, before, after, updated_at, lineage, valid, same),
))]
pub fn same_output_head<V: FnOnce() -> bool>(
    identical: bool,
    before: CaptureHead,
    after: CaptureHead,
    updated_at: &str,
    lineage: CaptureLineage,
    valid: V,
) -> bool {
    identical
        || (keeps_output_head(before, after, updated_at)
            && keeps_capture_lineage(lineage)
            && valid())
}

// Rule — A transcript prefix can be read from the same head, or from a later log position of the same lineage with a valid conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(readable =>
    requires transcript_prefix_has_one_answer(same_head, before, after, lineage, valid),
    ensures transcript_prefix_rule(same_head, before, after, lineage, valid, readable),
))]
pub fn reads_transcript_prefix<V: FnOnce() -> bool>(
    same_head: bool,
    before: CaptureHead,
    after: CaptureHead,
    lineage: CaptureLineage,
    valid: V,
) -> bool {
    same_head
        || (after.last_seq > before.last_seq
            && after.revision >= before.revision
            && keeps_capture_lineage(lineage)
            && valid())
}

// Rule — Read the history of an advance only for a recorded turn of a bound conversation on the same lineage and inside the window.
#[cfg_attr(verus_keep_ghost, verus_spec(possible =>
    ensures output_advance_rule(turn, before, after, bound, lineage, max_entries, possible),
))]
pub fn may_advance_output(
    turn: Option<u64>,
    before: CaptureHead,
    after: CaptureHead,
    bound: CaptureBinding,
    lineage: CaptureLineage,
    max_entries: u64,
) -> bool {
    let Some(turn) = turn else {
        return false;
    };
    permits_captured_turn(turn, before.last_seq, before.active_turn)
        && bound.conversation
        && bound.generation
        && keeps_capture_lineage(lineage)
        && permits_capture_window(
            before.revision,
            after.revision,
            before.last_seq,
            after.last_seq,
            max_entries,
        )
}

// Rule — Replay a batch only when it covers the exact advance of a bound turn on the same lineage. An empty batch needs the same head, and rows need a live Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(batch =>
    requires captured_batch_has_one_answer(turn, before, after, updated_at, bound, lineage, rows, max_entries, valid),
    ensures captured_advance_rule(turn, before, after, updated_at, bound, lineage, rows, max_entries, valid, batch),
))]
#[allow(clippy::too_many_arguments)]
pub fn open_captured_batch<V: FnOnce() -> bool>(
    turn: u64,
    before: CaptureHead,
    after: CaptureHead,
    updated_at: &str,
    bound: CaptureBinding,
    lineage: CaptureLineage,
    rows: u64,
    max_entries: u64,
    valid: V,
) -> CapturedBatch {
    if !permits_captured_turn(turn, before.last_seq, before.active_turn)
        || !bound.conversation
        || !bound.generation
        || updated_at.is_empty()
        || !keeps_capture_lineage(lineage)
        || !permits_captured_batch(
            before.revision,
            after.revision,
            before.last_seq,
            after.last_seq,
            rows,
            max_entries,
        )
    {
        return CapturedBatch::Refused;
    }
    if !valid() {
        return CapturedBatch::Refused;
    }
    if rows == 0 {
        return CapturedBatch::SameHead;
    }
    if !accepts_captured_rows(before.status) {
        return CapturedBatch::Refused;
    }
    CapturedBatch::Replay
}
