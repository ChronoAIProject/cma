//! Read bounds for the Agent artifact list and its lookahead row.

use cma_documents::rules::after_cursor;

/// A storage read selects one extra row and retains the original cursor.
pub struct ArtifactStorePage<'a> {
    pub take: usize,
    pub cursor: Option<&'a str>,
}

pub fn artifact_store_page(limit: u16, cursor: Option<&str>) -> ArtifactStorePage<'_> {
    ArtifactStorePage {
        take: usize::from(limit) + 1,
        cursor,
    }
}

/// A row belongs to the requested binding and advances past the cursor.
pub fn artifact_store_row_matches(same_binding: bool, id: &str, cursor: Option<&str>) -> bool {
    same_binding
        && match cursor {
            None => true,
            Some(cursor) => after_cursor(id.as_bytes(), cursor.as_bytes()),
        }
}
