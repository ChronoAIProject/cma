//! Scope and page rules for stored owner-allocation rankings.
use crate::sandbox_metrics::{Metric, MetricsError, Result};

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
    matches!(row_owner, Some(row) if row == owner)
        && matches!(source_owner, Some(source) if source == owner)
        && rank == Some(expected_rank as i64)
}

/// Accept finite nonnegative amounts, preserving the representation of signed zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_amount_bits_rule(bits, result)
))]
pub fn allocation_amount_bits(bits: u64) -> Option<u64> {
    if bits < 0x7ff0_0000_0000_0000 || bits == 0x8000_0000_0000_0000 {
        Some(bits)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_cursor_position_rule(owners, requested, result)
))]
pub fn allocation_cursor_position(owners: &[&str], requested: &str) -> Option<usize> {
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position <= owners.len(),
            forall |index: int| 0 <= index < position ==> (#[trigger] owners@[index])@ != requested@,
        decreases owners.len() - position
    ))]
    while position < owners.len() {
        if owners[position] == requested {
            return Some(position);
        }
        position += 1;
    }
    None
}

/// Advance the legacy signed rank after successfully pushing the row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_rank_rule(rank, result)
))]
pub fn allocation_rank(rank: i64) -> Option<i64> {
    rank.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_limit_rule(limit, cursor_length, result)
))]
pub fn allocation_limit(limit: Option<u16>, cursor_length: Option<usize>) -> Option<u16> {
    let limit = limit.unwrap_or(50);
    let cursor_valid = match cursor_length {
        None => true,
        Some(length) => length >= 1 && length <= 4096,
    };
    if (limit >= 1 && limit <= 200) && cursor_valid {
        Some(limit)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationMetric {
    pub field: &'static str,
    pub index: i64,
    pub unit: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_metric_rule(metric, result)))]
pub fn allocation_metric(metric: Metric) -> AllocationMetric {
    match metric {
        Metric::Cpu => AllocationMetric {
            field: "cpu_core_hours",
            index: 0,
            unit: "core-hours",
        },
        Metric::Memory => AllocationMetric {
            field: "memory_gib_hours",
            index: 1,
            unit: "GiB-hours",
        },
        Metric::Disk => AllocationMetric {
            field: "disk_gib_hours",
            index: 2,
            unit: "GiB-hours",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_member_rule(expected, actual, result)))]
pub fn allocation_member_matches(expected: &str, actual: Option<&str>) -> bool {
    matches!(actual, Some(actual) if actual == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_size_rule(count, reported, result)
))]
pub fn allocation_size(count: usize, reported: i64) -> bool {
    reported == count as i64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_page_length_rule(start, end, actual, result)
))]
pub fn allocation_page_length(start: usize, end: usize, actual: usize) -> bool {
    end.checked_sub(start) == Some(actual)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_cursor_amount_rule(cursor, committed, result)
))]
pub fn allocation_cursor_amount(cursor: Option<u64>, committed: u64) -> bool {
    cursor == Some(committed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocation_rank_at_rule(start, offset, result)
))]
pub fn allocation_rank_at(start: usize, offset: usize) -> Option<usize> {
    start.checked_add(offset)
}
