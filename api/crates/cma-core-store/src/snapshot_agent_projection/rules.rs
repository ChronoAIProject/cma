//! Bind a projected Agent to every required indexed field in its envelope.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_text_rule(expected@, observed@, result)))]
pub fn projection_text_matches(expected: [&str; 6], observed: [Option<&str>; 6]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= 6,
        projection_text_prefix(expected@, observed@, index as int),
        decreases 6 - index
    ))]
    while index < 6 {
        let Some(value) = observed[index] else {
            return false;
        };
        if value != expected[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_revision_rule(revision, stored, result)))]
pub fn projection_revision_matches(revision: u64, stored: Option<i64>) -> bool {
    matches!(stored, Some(value) if value >= 0 && value as u64 == revision)
}

/// The indexed fields of a projected Agent beside its decoded record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProjectedRow<'a> {
    pub expected: [&'a str; 6],
    pub observed: [Option<&'a str>; 6],
    pub revision: u64,
    pub stored_revision: Option<i64>,
    /// The stored incarnation of a segmented log beside the one of this Agent.
    pub incarnation: Option<(&'a str, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_agent_rule(row, result)))]
pub fn projected_agent_matches(row: ProjectedRow<'_>) -> bool {
    projection_revision_matches(row.revision, row.stored_revision)
        && projection_text_matches(row.expected, row.observed)
        && match row.incarnation {
            Some((stored, own)) => stored == own,
            None => true,
        }
}
