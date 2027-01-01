//! Decisions over caller-supplied observations. Ages are exact nanosecond counts.

use crate::{InstallResult, RuntimeSwitchKey, Scope};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Duration::MAX is u64::MAX seconds plus 999,999,999 nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DURATION_NANOS: u128 = 18_446_744_073_709_551_615_999_999_999;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const OUTBOUND_MAX_AGE_NANOS: u128 = 30_000_000_000;

// The public registry tests pin these unit enum discriminants.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const AUTHORITY_SCOPE: isize = 0;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CONSUMER_SCOPE: isize = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIRED_RETRY_KEY: isize = 12;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OUTBOUND_SWITCH: usize = 11;

// Rule — Use the canonical scope spelling in registry and snapshot digests.
#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures scope_wire_tag(scope, tag)))]
pub fn scope_wire_name(scope: isize) -> &'static str {
    if scope == CONSUMER_SCOPE {
        "event_gateway"
    } else {
        "agent_manager"
    }
}

// Rule — Use the canonical failure policy spelling in registry digests.
#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures failure_wire_tag(failure, tag)))]
pub fn failure_wire_name(failure: isize) -> &'static str {
    if failure == 1 {
        "deny_new_when_stale"
    } else {
        "hold_last_valid"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures effective_age(source_age, elapsed, r)))]
pub fn add_age(source_age: u128, elapsed: u128) -> u128 {
    // Accept the sum only if it fits both u128 and Duration.
    match source_age.checked_add(elapsed) {
        Some(total) if MAX_DURATION_NANOS.checked_sub(total).is_some() => total,
        _ => MAX_DURATION_NANOS,
    }
}

// Rule — Add the complete round trip to the projected age, preserving the stale mark.
#[cfg_attr(verus_keep_ghost, verus_spec(observation => ensures projection_observation_rule(wire_age_ms, round_trip_ns, stale, observation)))]
pub fn projection_observation(wire_age_ms: u64, round_trip_ns: u128, stale: bool) -> Observation {
    let wire_age_ns = u128::from(wire_age_ms) * 1_000_000;
    Observation {
        age: add_age(wire_age_ns, round_trip_ns),
        stale,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures stale_at(marked_stale, age, r)))]
pub fn is_stale(marked_stale: bool, age: u128) -> bool {
    marked_stale || age > OUTBOUND_MAX_AGE_NANOS
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures outbound_allowed(enabled, environment, age, r)))]
pub fn allows_outbound(enabled: Option<bool>, environment: bool, age: Option<u128>) -> bool {
    if let Some(true) = enabled {
        environment
            || match age {
                Some(age) => age <= OUTBOUND_MAX_AGE_NANOS,
                None => false,
            }
    } else {
        false
    }
}

// Rule — Resolve the outbound switch from the captured values before applying the write policy.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires outbound_lookup_available(lookup),
    ensures captured_outbound_rule(lookup, environment, age, allowed),
))]
pub fn allows_captured_outbound<F: FnOnce(usize) -> Option<bool>>(
    lookup: F,
    environment: bool,
    age: Option<u128>,
) -> bool {
    allows_outbound(lookup(OUTBOUND_SWITCH), environment, age)
}

/// The comparison orders the authority timestamp against the read start.
/// An absent comparison means an unconditional failure or an unrepresentable timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures failure_applies(marked_stale, authority_order, r)))]
pub fn should_mark_stale(marked_stale: bool, authority_order: Option<i8>) -> bool {
    !marked_stale
        && match authority_order {
            Some(order) => order <= 0,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Observation {
    pub age: u128,
    pub stale: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RevisionRefusal {
    EpochMismatch,
    OlderRevision,
    RevisionMismatch,
}

// The active catalog and the separate retained compatibility entry occupy distinct slots.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INSTALLATION_SWITCH_COUNT: usize = 13;
const _: () = assert!(INSTALLATION_SWITCH_COUNT == RuntimeSwitchKey::ALL.len() + 1);

/// The exact retained version and snapshot fields used by installation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InstallationSnapshot<'a> {
    pub epoch: u128,
    pub revision: i64,
    pub document_schema_version: u16,
    pub registry_version: u16,
    pub defaults_hash: &'a str,
    pub scope: Scope,
    pub values: [Option<bool>; INSTALLATION_SWITCH_COUNT],
    pub digest: &'a str,
}

// Rule — Match both absence and the present Boolean for every catalog key.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures installation_values(left@, right@, same)))]
pub fn same_installation_values(left: &[Option<bool>], right: &[Option<bool>]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len(),
            left.len() == right.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left.len() - index
    ))]
    while index < left.len() {
        let equal = match (left[index], right[index]) {
            (Some(left), Some(right)) => left == right,
            (None, None) => true,
            _ => false,
        };
        if !equal {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(left@ =~= right@); }
    true
}

/// Times are exact nanosecond offsets from the same monotonic observation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures installation(installed, offered, installed_at, offered_at, current, incoming, r)))]
pub fn compare_installation(
    installed: &InstallationSnapshot<'_>,
    offered: &InstallationSnapshot<'_>,
    installed_at: u128,
    offered_at: u128,
    current: Observation,
    incoming: Observation,
) -> Result<InstallResult, RevisionRefusal> {
    if installed.epoch != offered.epoch {
        Err(RevisionRefusal::EpochMismatch)
    } else if offered.revision < installed.revision {
        Err(RevisionRefusal::OlderRevision)
    } else if offered.revision > installed.revision {
        Ok(InstallResult::Installed)
    } else if installed.document_schema_version != offered.document_schema_version
        || installed.registry_version != offered.registry_version
        || installed.defaults_hash != offered.defaults_hash
        || matches!(installed.scope, Scope::EventGateway)
            != matches!(offered.scope, Scope::EventGateway)
        || installed.digest != offered.digest
        || !same_installation_values(&installed.values, &offered.values)
    {
        Err(RevisionRefusal::RevisionMismatch)
    } else if offered_at < installed_at {
        Ok(InstallResult::Unchanged)
    } else if incoming.age < add_age(current.age, offered_at - installed_at) {
        Ok(InstallResult::Refreshed)
    } else if incoming.stale && !current.stale {
        Ok(InstallResult::MarkedStale)
    } else {
        Ok(InstallResult::Unchanged)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallationUpdate<T, Time, Age> {
    Replace {
        snapshot: T,
        observed_at: Time,
        source_age: Age,
        stale: bool,
    },
    MarkStale,
    Keep,
}

/// Select the state update and carry every field of the offered observation.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures installation_update(decision, snapshot, observed_at, source_age, stale, update)))]
pub fn plan_installation_update<T, Time, Age>(
    decision: InstallResult,
    snapshot: T,
    observed_at: Time,
    source_age: Age,
    stale: bool,
) -> InstallationUpdate<T, Time, Age> {
    match decision {
        InstallResult::Installed | InstallResult::Refreshed => InstallationUpdate::Replace {
            snapshot,
            observed_at,
            source_age,
            stale,
        },
        InstallResult::MarkedStale => InstallationUpdate::MarkStale,
        InstallResult::Unchanged => InstallationUpdate::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures revision_valid(value, r)))]
pub fn revision_number(value: i64) -> bool {
    value >= 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures revision_successor(value, r)))]
pub fn next_revision(value: i64) -> Option<i64> {
    value.checked_add(1)
}

// Rule — Parse a canonical nonnegative signed 64-bit decimal revision.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures canonical_digits(bytes@, r)))]
pub fn revision_text(bytes: &[u8]) -> Option<i64> {
    let len = bytes.len();
    if len == 0 || len > 19 || (len > 1 && bytes[0] == b'0') {
        return None;
    }
    let mut index = 0;
    let mut value = Some(0i64);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= len <= 19,
            len == bytes.len(),
            len == 1 || bytes@[0] != b'0',
            index <= len,
            match value {
                Some(number) => 0 <= number && number as nat == revision_value(bytes@, index as int),
                None => revision_value(bytes@, index as int) > i64::MAX,
            },
            forall |i: int| 0 <= i < index ==> 48 <= #[trigger] bytes@[i] <= 57,
        decreases len - index
    ))]
    while index < len {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return None;
        }
        let digit = i64::from(byte - b'0');
        if let Some(number) = value {
            value = if number > (i64::MAX - digit) / 10 {
                None
            } else {
                Some(number * 10 + digit)
            };
        }
        index += 1;
    }
    value
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures version_supported(nil, schema, registry, current, retained, r)))]
pub fn compatible_version(
    nil: bool,
    schema: u16,
    registry: u16,
    current: bool,
    retained: bool,
) -> bool {
    !nil && schema == 1 && registry == 1 && (current || retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures in_scope(scope, owner, r)))]
pub fn scope_includes(scope: isize, owner: isize) -> bool {
    scope == AUTHORITY_SCOPE || (scope == CONSUMER_SCOPE && owner == CONSUMER_SCOPE)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures switch_active(key, r)))]
pub fn active_switch(key: isize) -> bool {
    key != RETIRED_RETRY_KEY
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures can_project(scope, r)))]
pub fn projection_source(scope: isize) -> bool {
    scope == AUTHORITY_SCOPE
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures wire_age(nanos, r)))]
pub fn projection_millis(nanos: u128) -> u64 {
    let whole = nanos / 1_000_000;
    if whole >= u64::MAX as u128 {
        u64::MAX
    } else if nanos.is_multiple_of(1_000_000) {
        whole as u64
    } else {
        (whole as u64) + 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projection_target(scope, r)))]
pub fn projection_scope(scope: isize) -> bool {
    scope == CONSUMER_SCOPE
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures complete_keys(retained, has_retry, active_complete, r)))]
pub fn valid_key_set(retained: bool, has_retry: bool, active_complete: bool) -> bool {
    retained == has_retry && active_complete
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retry_value(retained, override_value, r)))]
pub fn retry_override(retained: bool, override_value: Option<bool>) -> Option<bool> {
    match override_value {
        Some(value) => Some(value),
        None if retained => Some(false),
        None => None,
    }
}

// Rule — An entry decoded from the wire must be the first occurrence of its key.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures new_key(prior, accepted)))]
pub fn accepts_switch_entry(prior: Option<bool>) -> bool {
    prior.is_none()
}

// Rule — A projection is usable exactly when the advertised digest equals the computed digest.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures digest_matches(advertised, computed, accepted)))]
pub fn matching_digest(advertised: &str, computed: &str) -> bool {
    advertised == computed
}

// Rule — Compare catalog names by the first differing byte, using length to break prefix ties.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures key_order(left@, right@, order)))]
pub fn compare_key_names(left: &[u8], right: &[u8]) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len(),
            index <= right.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left.len() - index
    ))]
    while index < left.len() && index < right.len() {
        if left[index] < right[index] {
            return Ordering::Less;
        }
        if left[index] > right[index] {
            return Ordering::Greater;
        }
        index += 1;
    }
    if left.len() < right.len() {
        Ordering::Less
    } else if left.len() > right.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}
