//! Which stored rows settle an attempted or a retained publication.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The next stored row must be exactly the next attempted entry.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires forall |left: &'a E, right: &'a E| #[trigger] equal.requires((left, right)),
    ensures readback_attempted_row_rule(attempted@, offset, observed, equal, next),
))]
pub fn attempted_row<'a, E, F: Fn(&'a E, &'a E) -> bool>(
    attempted: &'a [E],
    offset: usize,
    observed: &'a E,
    equal: F,
) -> Option<usize> {
    if offset < attempted.len() && equal(&attempted[offset], observed) {
        Some(offset + 1)
    } else {
        None
    }
}

/// A range settles a publication only when none of its rows is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(settled =>
    ensures readback_rows_settled_rule(visited, expected, settled),
))]
pub fn rows_settled(visited: usize, expected: usize) -> bool {
    visited == expected
}

/// A retained receipt belongs to exactly the Agent that is stored now.
/// Each pair is the receipt's value and the current one.
#[cfg_attr(verus_keep_ghost, verus_spec(owned =>
    requires forall |left: &'a A, right: &'a A| #[trigger] equal.requires((left, right)),
    ensures readback_retained_source_rule(stored, current, equal, owner, incarnation, owned),
))]
pub fn retained_source<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A,
    current: &'a A,
    equal: F,
    owner: (&str, &str),
    incarnation: (&str, &str),
) -> bool {
    equal(stored, current) && owner.0 == owner.1 && incarnation.0 == incarnation.1
}

/// A legacy log has no retained publication, so its row is not decoded for one.
#[cfg_attr(verus_keep_ghost, verus_spec(applies =>
    requires readback_source_answers(legacy, source),
    ensures readback_retained_log_rule(legacy, source, applies),
))]
pub fn retained_log_applies<E, F: FnOnce() -> Result<bool, E>>(
    legacy: bool,
    source: F,
) -> Result<bool, E> {
    if legacy {
        return Ok(false);
    }
    source()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedRows {
    pub count: u16,
    pub limit: u16,
}

/// The range of a receipt has at most 65,535 rows. A receipt without a row still reads its head.
#[cfg_attr(verus_keep_ghost, verus_spec(rows =>
    ensures readback_retained_rows_rule(before, through, rows),
))]
pub fn retained_rows(before: i64, through: i64) -> Option<RetainedRows> {
    let count = through as i128 - before as i128;
    if 0 <= count && count <= 65_535 {
        let count = count as u16;
        Some(RetainedRows {
            count,
            limit: if count == 0 { 1 } else { count },
        })
    } else {
        None
    }
}

/// Every row of one publication has the time of its receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures readback_recorded_time_rule(entry, receipt, same),
))]
pub fn recorded_time(entry: &str, receipt: &str) -> bool {
    entry == receipt
}
