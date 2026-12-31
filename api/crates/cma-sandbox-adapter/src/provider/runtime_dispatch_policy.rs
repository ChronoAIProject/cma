#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;

#[cfg(verus_keep_ghost)]
include!("runtime_dispatch_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreDispatchList<'a> {
    Conflict,
    VersionMissing,
    Observed(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pre_dispatch_list_rule(
    row_count, cursor, version, result
)))]
pub fn pre_dispatch_list<'a>(
    row_count: usize,
    cursor: Option<&str>,
    version: Option<&'a str>,
) -> PreDispatchList<'a> {
    if row_count != 0 || matches!(cursor, Some(token) if !token.is_empty()) {
        return PreDispatchList::Conflict;
    }
    match version {
        Some(version) if !version.is_empty() => PreDispatchList::Observed(version),
        _ => PreDispatchList::VersionMissing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures dispatch_marker_matches_rule(
    observed, operation, requested, accepted
)))]
pub fn dispatch_marker_matches(observed: &str, operation: &str, requested: Option<&str>) -> bool {
    observed == operation && requested == Some(observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocationNameObservation {
    Incomplete,
    OriginalPresent,
    Replaced,
    Absent,
}

// Rule — Require a complete one-name list before considering the observed UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_name_rule(
    row_count, cursor, first_uid, original_uid, result
)))]
pub fn allocation_name_observation(
    row_count: usize,
    cursor: Option<&str>,
    first_uid: Option<&str>,
    original_uid: &str,
) -> AllocationNameObservation {
    if row_count > 1 || matches!(cursor, Some(token) if !token.is_empty()) {
        return AllocationNameObservation::Incomplete;
    }
    if row_count == 0 {
        return AllocationNameObservation::Absent;
    }
    if first_uid == Some(original_uid) {
        AllocationNameObservation::OriginalPresent
    } else {
        AllocationNameObservation::Replaced
    }
}

// Rule — The complete Pod inventory may contain at most 10,000 observations.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures owned_pod_count_rule(seen, page, total)))]
pub fn owned_pod_count(seen: usize, page: usize) -> Option<usize> {
    if seen > 10_000 || page > 10_000 - seen {
        None
    } else {
        Some(seen + page)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PodListVersion<'a> {
    Missing,
    Changed,
    Accepted(&'a str),
}

// Rule — Take the first nonempty Pod list version and require it on every subsequent page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pod_list_version_rule(
    previous, observed, result
)))]
pub fn pod_list_version<'a>(previous: Option<&str>, observed: Option<&'a str>) -> PodListVersion<'a> {
    let Some(observed) = observed else {
        return PodListVersion::Missing;
    };
    if observed.is_empty() {
        return PodListVersion::Missing;
    }
    if matches!(previous, Some(previous) if previous != observed) {
        return PodListVersion::Changed;
    }
    PodListVersion::Accepted(observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeDeleteList<'a> {
    Incomplete,
    OriginalPresent,
    VersionMissing,
    ObservePods(&'a str),
}

// Rule — After DELETE, wait on the original UID and preserve the complete list version when it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_delete_list_rule(
    row_count, cursor, first_uid, original_uid, version, result
)))]
pub fn runtime_delete_list<'a>(
    row_count: usize,
    cursor: Option<&str>,
    first_uid: Option<&str>,
    original_uid: &str,
    version: Option<&'a str>,
) -> RuntimeDeleteList<'a> {
    match allocation_name_observation(row_count, cursor, first_uid, original_uid) {
        AllocationNameObservation::Incomplete => RuntimeDeleteList::Incomplete,
        AllocationNameObservation::OriginalPresent => RuntimeDeleteList::OriginalPresent,
        AllocationNameObservation::Absent | AllocationNameObservation::Replaced => match version {
            Some(version) if !version.is_empty() => RuntimeDeleteList::ObservePods(version),
            _ => RuntimeDeleteList::VersionMissing,
        },
    }
}

// Rule — One owner reference with the original UID keeps the allocation live.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires owners.obeys_prophetic_iter_laws(),
    ensures owned_pod_uid_rule(owners, original_uid, found),
))]
pub fn contains_original_pod_owner<'a>(
    owners: impl Iterator<Item = &'a str>,
    original_uid: &str,
) -> bool {
    let mut owners = owners;
    owners.any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (uid@ == original_uid@)))]
        |uid: &str| uid == original_uid,
    )
}

// Rule — Use the exact recorded allocation scope and provider selector name.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures allocation_scope_rule(
    configured_scope, recorded_scope, namespaces, handle, name, allowed
)))]
pub fn allocation_scope_matches(
    configured_scope: Option<&str>,
    recorded_scope: &str,
    namespaces: (&str, &str),
    handle: &str,
    name: &str,
) -> bool {
    if configured_scope != Some(recorded_scope) || namespaces.0 != namespaces.1 || handle != name {
        return false;
    }
    let bytes = name.as_bytes();
    if bytes.len() > 253 {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= bytes.len(),
            bytes@ == name.spec_bytes(),
            forall|i: int| 0 <= i < position ==> provider_selector_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - position
    ))]
    while position < bytes.len() {
        let byte = bytes[position];
        if !(b'a' <= byte && byte <= b'z' || b'0' <= byte && byte <= b'9'
            || byte == b'-' || byte == b'.')
        {
            return false;
        }
        position += 1;
    }
    true
}

// These are the identity fields compared after ignoring the freshly observed binding version.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedIncarnation<'a> {
    pub scope: &'a str,
    pub namespace: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
    pub generation: i64,
    pub identity_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures bound_runtime_incarnation_rule(actual, expected, same)))]
pub fn bound_runtime_incarnation_matches(
    actual: RetainedIncarnation<'_>,
    expected: RetainedIncarnation<'_>,
) -> bool {
    actual.scope == expected.scope
        && actual.namespace == expected.namespace
        && actual.name == expected.name
        && actual.uid == expected.uid
        && actual.generation == expected.generation
        && actual.identity_digest == expected.identity_digest
}

// Rule — The observed map must supply the exact value for every expected metadata key.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires observations.obeys_prophetic_iter_laws(),
    ensures dispatch_metadata_rule(observations, allowed),
))]
pub fn dispatch_metadata_matches<'a>(
    observations: impl Iterator<Item = (&'a str, Option<&'a str>)>,
) -> bool {
    let mut observations = observations;
    !observations.any(
        #[cfg_attr(verus_keep_ghost, verus_spec(mismatch: bool => ensures mismatch == (
            pair.1 is None || pair.1->Some_0@ != pair.0@
        )))]
        |pair: (&str, Option<&str>)| pair.1 != Some(pair.0),
    )
}

// Rule — Strict allocation absence requires the exact provider identifier grammar and a nonzero version.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures allocation_absence_version_rule(version, allowed)))]
pub fn allocation_absence_version_allowed(version: &str) -> bool {
    cma_runtime_wire::provider_finality::identifier(version) && version != "0"
}
