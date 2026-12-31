//! Whole-publication semantic planning, independent of database transport.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("publication_spec.rs");

/// A publication carries at most one batch of source events.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PUBLICATION_ROWS: usize = 64;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationHead<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub created_at: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub creation_worktree: &'a str,
    pub revision: u64,
    pub sequence: u64,
}

// Rule — A bounded publication advances the log by its row count on the original identity without reducing its revision.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures publication_head_rule(current, next, rows, valid),
))]
pub fn valid_publication_head(
    current: PublicationHead<'_>,
    next: PublicationHead<'_>,
    rows: u64,
) -> bool {
    rows <= MAX_PUBLICATION_ROWS as u64
        && current.agent == next.agent
        && current.owner == next.owner
        && current.sandbox == next.sandbox
        && current.workspace == next.workspace
        && current.created_at == next.created_at
        && current.creation_key == next.creation_key
        && current.creation_fingerprint == next.creation_fingerprint
        && current.creation_worktree == next.creation_worktree
        && next.revision >= current.revision
        && current.sequence.checked_add(rows) == Some(next.sequence)
}

// Rule — All source rows in one publication have the same original time stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures publication_stamp_rule(stamps, valid)))]
pub fn valid_publication_stamps(stamps: &[&str]) -> bool {
    if stamps.is_empty() {
        return true;
    }
    let first = stamps[0];
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= index <= stamps@.len(),
            first@ == stamps@[0]@,
            forall |i: int| 0 <= i < index ==> (#[trigger] stamps@[i])@ == first@,
        decreases stamps@.len() - index,
    ))]
    while index < stamps.len() {
        if stamps[index] != first {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(stamps@[index as int]@ != stamps@[0]@);
            }
            return false;
        }
        index += 1;
    }
    true
}
