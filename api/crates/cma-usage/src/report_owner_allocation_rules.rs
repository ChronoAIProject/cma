//! Scope and page rules for stored owner-allocation rankings.
use crate::{
    sandbox_metrics::{MetricsError, Result},
    usage_export::completeness_rules::retained_text_matches,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_owner_allocation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    owner_allocation_access_rule(admin, result)
))]
pub fn owner_allocation_access(admin: bool) -> Result<()> {
    if admin {
        Ok(())
    } else {
        Err(MetricsError::Forbidden)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    owner_allocation_coverage_rule(members, expected, result)
))]
pub fn owner_allocation_coverage(members: i64, expected: Option<u64>) -> bool {
    match expected {
        Some(expected) => u64::try_from(members).ok() == Some(expected),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    owner_allocation_window_rule(count, cursor_position, limit, result)
))]
pub fn owner_allocation_window(
    count: usize,
    cursor_position: Option<usize>,
    limit: u16,
) -> Option<(usize, usize)> {
    let start = match cursor_position {
        Some(position) if position < count => position + 1,
        Some(_) => return None,
        None => 0,
    };
    let lookahead = limit as usize + 1;
    let remaining = count - start;
    Some((start, start + remaining.min(lookahead)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    owner_allocation_identity_rule(owner, row_owner, source_owner, rank, expected_rank, result)
))]
pub fn owner_allocation_identity(
    owner: &str,
    row_owner: Option<&str>,
    source_owner: Option<&str>,
    rank: Option<i64>,
    expected_rank: usize,
) -> bool {
    retained_text_matches(row_owner, owner)
        && retained_text_matches(source_owner, owner)
        && rank == Some(expected_rank as i64)
}
