//! When a checkpoint publication counts as committed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A checkpoint record is read only with the known schema.
#[cfg_attr(verus_keep_ghost, verus_spec(known =>
    ensures checkpoint_schema_rule(version, known)
))]
pub fn checkpoint_schema_known(version: i64) -> bool {
    version == DOCUMENT_SCHEMA_VERSION
}

// Rule — A publication is confirmed only by its own Sandbox content together with its own checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures checkpoint_publication_confirmed_rule(sandbox_matches, checkpoint_matches, confirmed)
))]
pub fn checkpoint_publication_confirmed(
    sandbox_matches: bool,
    checkpoint_matches: Option<bool>,
) -> bool {
    let checkpoint = match checkpoint_matches {
        Some(matches) => matches,
        None => false,
    };
    sandbox_matches && checkpoint
}
