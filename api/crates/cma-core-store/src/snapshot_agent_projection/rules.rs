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
