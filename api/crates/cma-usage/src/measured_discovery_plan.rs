#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_discovery_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DISCOVERY_PAGE_SIZE: usize = 32;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_minute_rule(timestamp, result)
))]
pub fn discovery_minute(timestamp: u64) -> Option<u64> {
    let upper = timestamp.checked_add(59)?;
    Some(upper / 60 * 60)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_authority_rule(namespace, issuer, expected_namespace, expected_issuer, first_minute, result)
))]
pub fn discovery_authority_matches(
    namespace: &str,
    issuer: &str,
    expected_namespace: &str,
    expected_issuer: &str,
    first_minute: u64,
) -> bool {
    namespace == expected_namespace && issuer == expected_issuer && first_minute.is_multiple_of(60)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_issuer_rule(expected, retained, result)
))]
pub fn discovery_issuer_matches(expected: &str, retained: &str) -> bool {
    expected == retained
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_start_rule(authority_start, rounded_source_start, result)
))]
pub fn discovery_start(authority_start: u64, rounded_source_start: u64) -> u64 {
    authority_start.max(rounded_source_start)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiscoveryWrite {
    Stream,
    DeliveryIndex,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiscoveryAction {
    Present,
    Create { minute: u64, writes: [DiscoveryWrite; 2] },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_action_rule(present, authority_start, source_start, result)
))]
pub fn discovery_action(
    present: bool,
    authority_start: u64,
    source_start: u64,
) -> Option<DiscoveryAction> {
    if present {
        return Some(DiscoveryAction::Present);
    }
    let rounded = discovery_minute(source_start)?;
    Some(DiscoveryAction::Create {
        minute: discovery_start(authority_start, rounded),
        writes: [DiscoveryWrite::Stream, DiscoveryWrite::DeliveryIndex],
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    discovery_resume_rule(count, previous, result)
))]
pub fn discovery_resume(count: usize, previous: Option<String>) -> Option<String> {
    if count >= DISCOVERY_PAGE_SIZE {
        previous
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_schedule_cursor_rule(keys@, result)
))]
pub fn measured_schedule_cursor(keys: &[String]) -> Option<&str> {
    if keys.is_empty() {
        None
    } else {
        Some(keys[keys.len() - 1].as_str())
    }
}
