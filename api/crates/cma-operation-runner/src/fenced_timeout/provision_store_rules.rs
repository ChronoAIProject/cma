//! Qualify the original cold Create bootstrap receipt and Home dispatch read.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_store_rules_spec.rs");

/// The bootstrap receipt binds the original effect key and current writer.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures cold_publication_receipt_result(kind, current_fence, original_key, reply_fence, reply_key, accepted),
))]
pub fn cold_publication_receipt_matches(
    kind: MajorOpKind,
    current_fence: u64,
    original_key: &str,
    reply_fence: u64,
    reply_key: &str,
) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox)
        && reply_fence == current_fence
        && reply_key == original_key
}

/// Matching the complete BSON marker identifies its persisted dispatch format.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ColdHomeMarker {
    Other,
    Legacy,
    SingleSend,
}

/// Observations made in order during an independent Home acknowledgement read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdHomeAck {
    Absent,
    Stored,
    Decoded,
    Qualified(bool),
}

/// The exact next read or outcome after the Home grant has already been used.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeReplay {
    Conflict,
    Observe,
    Decode,
    VerifyOriginal,
    Accept,
}

/// A legacy marker can be observed but cannot authorize a saved acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures cold_home_replay_result(marker, acknowledgement, route),
))]
pub fn cold_home_replay(marker: ColdHomeMarker, acknowledgement: ColdHomeAck) -> ColdHomeReplay {
    match (marker, acknowledgement) {
        (ColdHomeMarker::Other, _) => ColdHomeReplay::Conflict,
        (_, ColdHomeAck::Absent) => ColdHomeReplay::Observe,
        (_, ColdHomeAck::Stored) => ColdHomeReplay::Decode,
        (ColdHomeMarker::SingleSend, ColdHomeAck::Decoded) => ColdHomeReplay::VerifyOriginal,
        (ColdHomeMarker::SingleSend, ColdHomeAck::Qualified(true)) => ColdHomeReplay::Accept,
        _ => ColdHomeReplay::Conflict,
    }
}
