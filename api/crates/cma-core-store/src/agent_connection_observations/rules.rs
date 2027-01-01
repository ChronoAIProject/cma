//! Decide when a validated connection row may be reused and how much the cache may hold.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ENTRIES: usize = 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ID_BYTES: usize = 512;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ROW_BYTES: usize = 262_144;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_BYTES: usize = 16_777_216;

/// What the cache may do for one row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheUse {
    /// The row has no usable identity.
    Bypass,
    /// The row replaces an older entry but is too large to keep.
    Replace,
    Keep,
}

/// The bytes that one entry holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EntrySize {
    pub row: usize,
    pub id: usize,
    pub agent: usize,
    pub sandbox: usize,
    pub conversation: usize,
}

// Rule — Only a row with an identity of at most 512 bytes uses the cache, and only at most 256 KiB are kept.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_use_rule(id_bytes, row_bytes, result)))]
pub fn cache_use(id_bytes: Option<usize>, row_bytes: usize) -> CacheUse {
    match id_bytes {
        Some(bytes) if bytes <= MAX_ID_BYTES => {
            if row_bytes <= MAX_ROW_BYTES {
                CacheUse::Keep
            } else {
                CacheUse::Replace
            }
        }
        _ => CacheUse::Bypass,
    }
}

// Rule — An entry lives while time remains until its fixed end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entry_live_rule(remaining_ns, result)))]
pub fn entry_live(remaining_ns: u128) -> bool {
    remaining_ns > 0
}

// Rule — Reuse a validated row only while its entry lives and only for exactly the same bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(reuse =>
    requires forall |left: &'a [u8], right: &'a [u8]| #[trigger] equal.requires((left, right)),
        forall |left: &'a [u8], right: &'a [u8], yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures observation_reuse_rule(kept, row, equal, reuse)
))]
pub fn observation_reusable<'a, F: Fn(&'a [u8], &'a [u8]) -> bool>(
    kept: Option<(u128, &'a [u8])>,
    row: &'a [u8],
    equal: F,
) -> bool {
    match kept {
        Some((remaining_ns, bytes)) => entry_live(remaining_ns) && equal(bytes, row),
        None => false,
    }
}

// Rule — Admit an entry with its full charge only below both limits; a full cache keeps its entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_admission_rule(entries, bytes, size, result)))]
pub fn admitted_charge(entries: usize, bytes: usize, size: &EntrySize) -> Option<usize> {
    let charge = size
        .row
        .checked_add(size.id)?
        .checked_add(size.agent)?
        .checked_add(size.sandbox)?
        .checked_add(size.conversation)?;
    let total = bytes.checked_add(charge)?;
    if entries < MAX_ENTRIES && total <= MAX_BYTES {
        Some(charge)
    } else {
        None
    }
}

// Rule — Only a completed pass keeps the cache.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pass_clears_rule(complete, result)))]
pub fn pass_clears(complete: bool) -> bool {
    !complete
}
