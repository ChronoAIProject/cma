use super::{comment_removal, revocation, DocumentComment, DocumentError, StoredLink};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retention_spec.rs");

/// Rule — Remove all matching link IDs in place, keeping the complete ordered remainder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revoke_links_result(old(rows)@, final(rows)@, id, result)))]
pub fn revoke_links(rows: &mut Vec<StoredLink>, id: &str) -> Result<(), DocumentError> {
    let before = rows.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), rows.len() <= old(rows)@.len(),
            link_prefix(rows@, id, index as int),
            link_retained(old(rows)@, rows@, id),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if rows[index].metadata.id.as_str() == id {
            rows.remove(index);
        } else {
            index += 1;
        }
    }
    revocation(rows.len() != before)
}

/// Rule — Authorize the first matching comment before removing every matching ID.
/// Keep the ordered remainder and leave the input unchanged on refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erase_comments_result(old(rows)@, final(rows)@, id, owner, caller, result)))]
pub fn erase_comments(
    rows: &mut Vec<DocumentComment>,
    id: &str,
    owner: &str,
    caller: &str,
) -> Result<(), DocumentError> {
    comment_removal(rows, id, owner, caller)?;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), rows.len() <= old(rows)@.len(),
            comment_prefix(rows@, id, index as int),
            comment_retained(old(rows)@, rows@, id),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if rows[index].id.as_str() == id {
            rows.remove(index);
        } else {
            index += 1;
        }
    }
    Ok(())
}
