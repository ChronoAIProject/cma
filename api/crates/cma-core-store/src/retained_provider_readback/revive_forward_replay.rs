//! Qualify the existing forward Revive receipt before replaying publication.

use crate::rules::retained_text;
use mongodb::bson::Document;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_forward_replay_spec.rs");

// Rule — Replay requires the exact stored dispatch and publication receipt digests.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures revive_forward_replay_matches_rule(stored, expected, matches)
))]
pub fn revive_forward_replay_matches(
    stored: (Option<&str>, Option<&str>),
    expected: (&str, &str),
) -> bool {
    retained_text(stored.0, expected.0).is_ok()
        && retained_text(stored.1, expected.1).is_ok()
}

// formal: blocked — Read the dispatch document and both scalar digest fields. | BSON Document | revive_forward_replay_matches decides exact equality on the returned row. | revive_forward_replay::the_forward_replay_needs_both_scalar_digests
pub fn revive_forward_replay_row_matches(
    row: &Document,
    dispatch_sha256: &str,
    receipt_sha256: &str,
) -> bool {
    let dispatch = row
        .get_document("op_revive_dispatch")
        .and_then(|dispatch| dispatch.get_str("payload_sha256"))
        .ok();
    let receipt = row.get_str("op_revive_receipt_sha256").ok();
    revive_forward_replay_matches((dispatch, receipt), (dispatch_sha256, receipt_sha256))
}
