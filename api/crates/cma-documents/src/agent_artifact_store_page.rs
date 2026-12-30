//! Read bounds for the Agent artifact list and its lookahead row.

use crate::rules::after_cursor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_store_page_spec.rs");

/// A storage read selects one extra row and retains the original cursor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArtifactStorePage<'a> {
    pub take: usize,
    pub cursor: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_store_page_result(limit, cursor, result)))]
pub fn artifact_store_page(limit: u16, cursor: Option<&str>) -> ArtifactStorePage<'_> {
    ArtifactStorePage {
        take: limit as usize + 1,
        cursor,
    }
}

/// A row belongs to the requested binding and advances past the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_store_row_matches_result(same_binding, id, cursor, result)))]
pub fn artifact_store_row_matches(same_binding: bool, id: &str, cursor: Option<&str>) -> bool {
    same_binding
        && match cursor {
            None => true,
            Some(cursor) => after_cursor(id.as_bytes(), cursor.as_bytes()),
        }
}
