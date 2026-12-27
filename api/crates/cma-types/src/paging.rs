//! Bounded cursor paging shared by retained store ports.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("paging_spec.rs");
use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_PAGE_SIZE: u32 = 50;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_SIZE: u32 = 200;

/// One bounded store request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PageRequest {
    pub limit: u32,
    pub cursor: Option<String>,
}

impl PageRequest {
    // formal: core — Check limit 1 through 200 before the optional nonempty cursor and preserve both on success. | paging::validation::page
    pub fn new(limit: u32, cursor: Option<String>) -> Result<Self, crate::CoreError> {
        let (limit, _) =
            validation::page(limit, cursor.as_deref().map(str::as_bytes)).map_err(page_error)?;
        Ok(Self { limit, cursor })
    }
}

pub(crate) mod validation;

// formal: blocked — Translate either refusal to its public message.
pub(crate) fn page_error(error: validation::PageError) -> crate::CoreError {
    crate::CoreError::InvalidRequest(match error {
        validation::PageError::Limit => format!("page limit must be between 1 and {MAX_PAGE_SIZE}"),
        validation::PageError::Cursor => "page cursor must not be empty".into(),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Default for PageRequest {
    // Projection — The first PageRequest uses the documented default and no cursor.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures first_page(r)))]
    fn default() -> Self {
        Self {
            limit: DEFAULT_PAGE_SIZE,
            cursor: None,
        }
    }
}

/// One page and the opaque cursor for the following page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<T> Page<T> {
    // Projection — The Page constructor preserves items and the next cursor.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures same_page(items, next_cursor, r)))]
    pub fn new(items: Vec<T>, next_cursor: Option<String>) -> Self {
        Self { items, next_cursor }
    }
}
