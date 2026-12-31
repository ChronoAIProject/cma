//! Bounds of the verified source pages that a process keeps for later reads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_cache_spec.rs");

/// The most bytes that all kept pages use together.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CACHED_BYTES: usize = 64 * 1024 * 1024;
/// The most bytes in one kept page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
/// The most kept pages.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CACHED_PAGES: usize = 256;
/// The most rows in one kept page: a full replay and the row before it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_ROWS: usize = 201;

// Rule — The oldest page leaves the cache while the new page exceeds the byte limit or no place is free.
#[cfg_attr(verus_keep_ghost, verus_spec(evicts =>
    ensures cache_eviction_rule(used, added, pages, evicts),
))]
pub fn evicts_cached_page(used: usize, added: usize, pages: usize) -> bool {
    pages >= MAX_CACHED_PAGES || added > MAX_CACHED_BYTES || used > MAX_CACHED_BYTES - added
}

// Rule — A page is kept only within the byte and row limits of one page.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    ensures cacheable_page_rule(bytes, rows, kept),
))]
pub fn cacheable_page(bytes: usize, rows: usize) -> bool {
    bytes <= MAX_PAGE_BYTES && rows <= MAX_PAGE_ROWS
}
