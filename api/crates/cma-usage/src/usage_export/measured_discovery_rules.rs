use super::{measured_publish_rules::MeasuredPositions, EvidenceError};
use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_discovery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_minute_rule(at, result)
))]
pub fn discovery_minute(at: u64) -> Result<u64, EvidenceError> {
    let upper = at.checked_add(59).ok_or(EvidenceError::Corrupt)?;
    Ok(upper / 60 * 60)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_authority_rule(namespace, issuer, expected_namespace, expected_issuer, start, result)
))]
pub fn discovery_authority_matches(
    namespace: &str,
    issuer: &str,
    expected_namespace: &str,
    expected_issuer: &str,
    start: u64,
) -> bool {
    matches!(compare_utf8(namespace, expected_namespace), Equal)
        && matches!(compare_utf8(issuer, expected_issuer), Equal)
        && start.is_multiple_of(60)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_positions_rule(authority_start, source_start, result)
))]
pub fn discovery_positions(authority_start: u64, source_start: u64) -> MeasuredPositions {
    let start = authority_start.max(source_start);
    MeasuredPositions {
        next: start,
        replay: start,
        replay_turn: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_page_rule(count, result)
))]
pub fn discovery_full_page(count: usize) -> bool {
    count >= 32
}
