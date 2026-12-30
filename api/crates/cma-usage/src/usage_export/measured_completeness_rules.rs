use super::measured_preparation_rules::measured_input_identity;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_completeness_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredCompletenessSubject<'a> {
    pub epoch: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_completeness_subject_rule(retained, expected, result)
))]
pub fn measured_completeness_subject(
    retained: MeasuredCompletenessSubject<'_>,
    expected: MeasuredCompletenessSubject<'_>,
) -> bool {
    measured_input_identity(
        [retained.epoch, retained.owner, retained.sandbox],
        [expected.epoch, expected.owner, expected.sandbox],
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_newer_mapping_hold_rule(held, retained, candidate, result)
))]
pub fn measured_newer_mapping_hold(held: bool, retained: Option<u64>, candidate: i64) -> bool {
    if !held {
        return false;
    }
    match retained {
        Some(revision) => revision > candidate as u64,
        None => false,
    }
}
