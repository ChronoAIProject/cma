#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PointPage {
    Invalid,
    Exhausted,
    Read { first: u64, last: u64 },
}

// Rule — Read a contiguous page strictly after the cursor and within the captured turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_point_page_rule(turn, through, after, limit, maximum, result)))]
pub fn point_page(turn: u64, through: u64, after: u64, limit: u16, maximum: usize) -> PointPage {
    if limit == 0 || limit as usize > maximum || after < turn.saturating_sub(1) || after > through {
        return PointPage::Invalid;
    }
    let last = through.min(after.saturating_add(limit as u64));
    if last == after {
        PointPage::Exhausted
    } else {
        PointPage::Read {
            first: after + 1,
            last,
        }
    }
}
