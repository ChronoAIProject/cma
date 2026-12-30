//! Shared bounded cursor pagination for the in-memory stores.
use super::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use super::runtime_activity::activity_ids_ordered;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pagination_spec.rs");

/// The store permits a positive page of at most 200 rows. The cursor is opaque.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_page_limit_rule(limit, result)))]
pub fn check_store_page_limit(limit: u16) -> Result<usize, SandboxStoreError> {
    if limit == 0 || limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    Ok(usize::from(limit))
}

/// The cursor is the last emitted row, and exists only when another row follows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_page_selection_rule(rows, limit, result)))]
pub fn store_page_selection(rows: usize, limit: usize) -> (usize, Option<usize>) {
    if rows <= limit {
        (rows, None)
    } else {
        (limit, limit.checked_sub(1))
    }
}

/// An opaque cursor excludes every row at its key as well as earlier keys.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_page_after_rule(key, cursor, result)))]
pub fn store_key_after_cursor(key: &[u8], cursor: Option<&[u8]>) -> bool {
    match cursor {
        None => true,
        Some(previous) => activity_ids_ordered(previous, key),
    }
}

// formal: blocked — Stable sorting moves stored rows with their values. | store_page_limit_rule, store_page_after_rule, store_page_selection_rule
pub fn page<T: Clone>(
    mut values: Vec<(String, T)>,
    request: &PageRequest,
) -> Result<Page<T>, SandboxStoreError> {
    let limit = check_store_page_limit(request.limit)?;
    values.sort_by(|left, right| left.0.cmp(&right.0));
    if let Some(cursor) = &request.cursor {
        values.retain(|(key, _)| store_key_after_cursor(key.as_bytes(), Some(cursor.as_bytes())));
    }
    let (len, cursor) = store_page_selection(values.len(), limit);
    values.truncate(len);
    let next = cursor.map(|index| values[index].0.clone());
    Ok(Page {
        items: values.into_iter().map(|(_, value)| value).collect(),
        next,
    })
}
