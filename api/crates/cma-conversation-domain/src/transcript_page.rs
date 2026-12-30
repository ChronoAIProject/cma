//! Transcript page request shape.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transcript_page_spec.rs");

/// Accept an initial transcript page or a complete continuation within the page cap.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    accepted == transcript_page_shape(turn, after, through, limit)
))]
pub fn valid_transcript_page(
    turn: Option<u64>,
    after: Option<u64>,
    through: Option<u64>,
    limit: u16,
) -> bool {
    (1..=32).contains(&limit)
        && match (turn, after, through) {
            (None, None, None) => true,
            (Some(turn), Some(after), Some(through)) => turn != 0 && after < through,
            _ => false,
        }
}
