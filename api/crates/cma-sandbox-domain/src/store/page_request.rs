use super::{check_store_page_limit, SandboxStoreError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_SIZE: u16 = 200;
const _: () = assert!(cma_types::MAX_PAGE_SIZE == MAX_PAGE_SIZE as u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: u16,
    pub cursor: Option<String>,
}

impl PageRequest {
    // formal: core — Keep the cursor of a page with an admitted size. | store::pagination::check_store_page_limit
    pub fn new(limit: u16, cursor: Option<String>) -> Result<Self, SandboxStoreError> {
        // Sandbox stores retain the cursor for the owning endpoint to interpret.
        check_store_page_limit(limit)?;
        Ok(Self { limit, cursor })
    }
}

impl Default for PageRequest {
    // formal: no decision — Ask for the first page at its largest size.
    fn default() -> Self {
        Self {
            limit: MAX_PAGE_SIZE,
            cursor: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}
