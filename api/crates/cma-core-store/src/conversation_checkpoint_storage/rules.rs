#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationKind {
    Live,
    Settlement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FieldWrite {
    Lease,
    Checkpoint,
}

// Rule — Live publication records the lease before the checkpoint. Settlement writes only the checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_fields_rule(kind, result)))]
pub fn fields(kind: PublicationKind) -> (Option<FieldWrite>, FieldWrite) {
    let lease = match kind {
        PublicationKind::Live => Some(FieldWrite::Lease),
        PublicationKind::Settlement => None,
    };
    (lease, FieldWrite::Checkpoint)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckpointAnchor<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub turn: Option<u64>,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SuccessorAnchor<'a> {
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub turn: Option<u64>,
    pub sequence: u64,
}

// Rule — An attachment may use only the exact retained checkpoint for its reopened successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopened_stream_rule(checkpoint, successor, target, result)))]
pub fn may_reopen(
    checkpoint: CheckpointAnchor<'_>,
    successor: SuccessorAnchor<'_>,
    target: u64,
) -> bool {
    matches!(successor.conversation, Some(conversation) if conversation == checkpoint.conversation)
        && checkpoint.generation == target
        && successor.generation == Some(checkpoint.generation)
        && successor.turn == checkpoint.turn
        && successor.sequence == checkpoint.sequence
}
