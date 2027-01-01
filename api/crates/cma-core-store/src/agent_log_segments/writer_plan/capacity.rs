//! Entry and byte limits for ordinary and terminal Agent log publications.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("capacity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const NORMAL: (u64, usize) = (10_000, 67_108_864);
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const STOP: (u64, usize) = (10_064, 68_681_728);
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const DELETE: (u64, usize) = (10_128, 69_206_016);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendCapacity {
    Normal,
    StopOrFailure,
    Delete,
}

impl AppendCapacity {
    // Rule — Ordinary publication gets the base budget. Stop and failure add the stop reserve. Deletion adds both reserves.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_capacity(self, result)))]
    pub fn limits(self) -> (u64, usize) {
        match self {
            Self::Normal => NORMAL,
            Self::StopOrFailure => STOP,
            Self::Delete => DELETE,
        }
    }
}

// Rule — Bound both signed totals by the category's segment ceilings and refuse either signed overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures publication_segment_fits(class, existing, pending, fits)))]
pub fn segment_fits(class: AppendCapacity, existing: (i64, i64), pending: (i64, i64)) -> bool {
    let (max_count, max_bytes) = class.limits();
    let Some(count) = existing.0.checked_add(pending.0) else {
        return false;
    };
    if count > max_count as i64 {
        return false;
    }
    let Some(bytes) = existing.1.checked_add(pending.1) else {
        return false;
    };
    bytes <= max_bytes as i64
}
