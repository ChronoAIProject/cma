verus! {

pub open spec fn scope_wire_tag(scope: isize, tag: &'static str) -> bool {
    (tag@ == "event_gateway"@) == (scope == 1)
        && (tag@ == "agent_manager"@) == (scope != 1)
}

pub open spec fn failure_wire_tag(failure: isize, tag: &'static str) -> bool {
    (tag@ == "deny_new_when_stale"@) == (failure == 1)
        && (tag@ == "hold_last_valid"@) == (failure != 1)
}

pub open spec fn effective_age(source_age: u128, elapsed: u128, result: u128) -> bool {
    let total = source_age as int + elapsed as int;
    let limit = 18_446_744_073_709_551_615_999_999_999int;
    result as int == if total <= limit { total } else { limit }
}

pub open spec fn projection_observation_rule(
    wire_age_ms: u64, round_trip_ns: u128, stale: bool, observation: Observation,
) -> bool {
    let total = wire_age_ms as int * 1_000_000 + round_trip_ns as int;
    let limit = 18_446_744_073_709_551_615_999_999_999int;
    &&& observation.age as int == if total <= limit { total } else { limit }
    &&& observation.stale == stale
}

pub open spec fn stale_at(marked_stale: bool, age: u128, result: bool) -> bool {
    result == (marked_stale || age > 30_000_000_000)
}

pub open spec fn outbound_allowed(
    enabled: Option<bool>, environment: bool, age: Option<u128>, result: bool,
) -> bool {
    result == (enabled == Some(true)
        && (environment || (age.is_some() && age->Some_0 <= 30_000_000_000)))
}

#[verifier::prophetic]
pub open spec fn outbound_lookup_available<F: FnOnce(usize) -> Option<bool>>(lookup: F) -> bool {
    forall |index: usize| #[trigger] lookup.requires((index,))
}

#[verifier::prophetic]
pub open spec fn captured_outbound_rule<F: FnOnce(usize) -> Option<bool>>(
    lookup: F, environment: bool, age: Option<u128>, allowed: bool,
) -> bool {
    exists |enabled: Option<bool>| #[trigger] lookup.ensures((11usize,), enabled)
        && outbound_allowed(enabled, environment, age, allowed)
}

pub open spec fn failure_applies(
    marked_stale: bool, authority_order: Option<i8>, result: bool,
) -> bool {
    result == (!marked_stale && (!authority_order.is_some() || authority_order->Some_0 <= 0))
}

pub open spec fn installation_values(
    left: Seq<Option<bool>>, right: Seq<Option<bool>>, same: bool,
) -> bool {
    same == (left =~= right)
}

pub open spec fn installation_payload(
    installed: &InstallationSnapshot, offered: &InstallationSnapshot,
) -> bool {
    &&& installed.document_schema_version == offered.document_schema_version
    &&& installed.registry_version == offered.registry_version
    &&& installed.defaults_hash@ == offered.defaults_hash@
    &&& installed.scope == offered.scope
    &&& installed.digest@ == offered.digest@
    &&& installed.values@ =~= offered.values@
}

pub open spec fn installation(
    installed: &InstallationSnapshot, offered: &InstallationSnapshot,
    installed_at: u128, offered_at: u128, current: Observation, incoming: Observation,
    result: Result<InstallResult, RevisionRefusal>,
) -> bool {
    let same_epoch = installed.epoch == offered.epoch;
    let current_revision = installed.revision;
    let incoming_revision = offered.revision;
    let same_snapshot = installation_payload(installed, offered);
    let observation_regresses = offered_at < installed_at;
    let same_revision = incoming_revision == current_revision;
    let can_refresh = same_epoch && same_revision && same_snapshot && !observation_regresses;
    let elapsed = offered_at as int - installed_at as int;
    let current_age = if elapsed < 0 { current.age as int } else { current.age as int + elapsed };
    let younger = incoming.age < current_age && incoming.age < MAX_DURATION_NANOS;
    let new_failure = incoming.stale && !current.stale;
    &&& (result == Err(RevisionRefusal::EpochMismatch)) == !same_epoch
    &&& (result == Err(RevisionRefusal::OlderRevision)) == (same_epoch && incoming_revision < current_revision)
    &&& (result == Err(RevisionRefusal::RevisionMismatch)) == (same_epoch && same_revision && !same_snapshot)
    &&& (result == Ok(InstallResult::Installed)) == (same_epoch && incoming_revision > current_revision)
    &&& (result == Ok(InstallResult::Refreshed)) == (can_refresh && younger)
    &&& (result == Ok(InstallResult::MarkedStale)) == (can_refresh && !younger && new_failure)
    &&& (result == Ok(InstallResult::Unchanged))
        == (same_epoch && same_revision && same_snapshot
            && (observation_regresses || (!younger && !new_failure)))
}

pub open spec fn installation_update<T, Time, Age>(
    decision: InstallResult,
    snapshot: T,
    observed_at: Time,
    source_age: Age,
    stale: bool,
    update: InstallationUpdate<T, Time, Age>,
) -> bool {
    let replace = decision == InstallResult::Installed || decision == InstallResult::Refreshed;
    &&& (update is MarkStale) == (decision == InstallResult::MarkedStale)
    &&& (update is Keep) == (decision == InstallResult::Unchanged)
    &&& (update == InstallationUpdate::Replace { snapshot, observed_at, source_age, stale }) == replace
}

pub open spec fn revision_valid(value: i64, result: bool) -> bool {
    result == (0 <= value)
}

pub open spec fn revision_successor(value: i64, result: Option<i64>) -> bool {
    result == (if value == i64::MAX { None } else { Some((value + 1) as i64) })
}

pub open spec fn revision_digit(byte: u8) -> nat {
    if 48 <= byte <= 57 { (byte - 48) as nat } else { 0 }
}

pub open spec fn revision_value(bytes: Seq<u8>, end: int) -> nat
    decreases end,
{
    if end <= 0 {
        0
    } else {
        10 * revision_value(bytes, end - 1) + revision_digit(bytes[end - 1])
    }
}

pub open spec fn canonical_digits(bytes: Seq<u8>, result: Option<i64>) -> bool {
    let len = bytes.len() as int;
    let digits = forall |i: int| 0 <= i < len ==> 48 <= #[trigger] bytes[i] <= 57;
    let number = revision_value(bytes, len);
    if 1 <= len <= 19 && (len == 1 || bytes[0] != b'0') && digits && number <= i64::MAX {
        result is Some && result->Some_0 as int == number as int
    } else {
        result is None
    }
}

pub open spec fn version_supported(
    nil: bool, schema: u16, registry: u16, current: bool, retained: bool,
    result: bool,
) -> bool {
    result == (!nil && schema == 1 && registry == 1 && (retained || current))
}

pub open spec fn in_scope(scope: isize, owner: isize, result: bool) -> bool {
    result == (scope == 0 || (scope == 1 && owner == 1))
}

pub open spec fn switch_active(key: isize, result: bool) -> bool {
    result == (key != 12)
}

pub open spec fn can_project(scope: isize, result: bool) -> bool {
    result == (scope == 0)
}

pub open spec fn wire_age(nanos: u128, result: u64) -> bool {
    let rounded = (nanos as int + 999_999) / 1_000_000;
    result as int == if rounded > u64::MAX { u64::MAX as int } else { rounded }
}

pub open spec fn projection_target(scope: isize, result: bool) -> bool {
    result == (scope == 1)
}

pub open spec fn complete_keys(
    retained: bool, has_retry: bool, active_complete: bool,
    result: bool,
) -> bool {
    result == (active_complete && retained == has_retry)
}

pub open spec fn retry_value(
    retained: bool, override_value: Option<bool>,
    result: Option<bool>,
) -> bool {
    result == (if retained && override_value.is_none() { Some(false) } else { override_value })
}

pub open spec fn new_key(prior: Option<bool>, accepted: bool) -> bool {
    accepted == match prior { Some(_) => false, None => true }
}

pub open spec fn digest_matches(advertised: &str, computed: &str, accepted: bool) -> bool {
    accepted == (advertised@ =~= computed@)
}

pub open spec fn prefix_matches(left: Seq<u8>, right: Seq<u8>, length: int) -> bool {
    forall |i: int| 0 <= i < length ==> #[trigger] left[i] == right[i]
}

pub open spec fn key_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    (left.len() < right.len() && prefix_matches(left, right, left.len() as int))
        || (exists |i: int| 0 <= i < left.len() && i < right.len()
            && prefix_matches(left, right, i) && #[trigger] left[i] < right[i])
}

pub open spec fn key_order(left: Seq<u8>, right: Seq<u8>, order: std::cmp::Ordering) -> bool {
    use std::cmp::Ordering;

    match order {
        Ordering::Less => key_less(left, right),
        Ordering::Greater => key_less(right, left),
        Ordering::Equal => left =~= right,
    }
}

}
