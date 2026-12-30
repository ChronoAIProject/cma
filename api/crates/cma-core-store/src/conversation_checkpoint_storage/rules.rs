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

// Rule — A reopened stream can provide an attachment only from its validated successor generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopened_stream_rule(runtime, expected, matching_checkpoint, result)))]
pub fn may_reopen(runtime: u64, expected: u64, matching_checkpoint: bool) -> bool {
    runtime == expected && matching_checkpoint
}
