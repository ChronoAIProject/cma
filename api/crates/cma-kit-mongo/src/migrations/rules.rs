//! Decisions over decoded durable migration records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Select the first exact migration ID in catalog order.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures migration_position_rule(ids, requested, found)))]
pub fn migration_position(ids: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] ids@[i]@ != requested@,
        decreases ids.len() - index
    ))]
    while index < ids.len() {
        if ids[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — Compare supplied and expected checksums exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures checksum_matches_rule(supplied, expected, matches)))]
pub fn checksum_matches(supplied: &str, expected: &str) -> bool {
    supplied == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Receipt {
    Missing,
    Text,
    Invalid,
}

/// Rule — Unfinished manifests require no receipt and completed manifests require a text receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_state_rule(completed, receipt, result)))]
pub fn completion_state(completed: Option<bool>, receipt: Receipt) -> Result<bool, &'static str> {
    match (completed, receipt) {
        (None, _) => Err("migration completion malformed"),
        (Some(false), Receipt::Missing) => Ok(false),
        (Some(true), Receipt::Text) => Ok(true),
        _ => Err("migration completion receipt missing or premature"),
    }
}

/// Rule — An abort may follow only its immediately preceding fence without overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures next_fence_matches_rule(previous, claimed, valid)))]
pub fn next_fence_matches(previous: i64, claimed: i64) -> bool {
    previous != i64::MAX && previous + 1 == claimed
}

/// Rule — Only an update of one matching row confirms authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_one_match_rule(count, refusal, result)))]
pub fn require_one_match<E>(count: u64, refusal: E) -> Result<(), E> {
    if count == 1 {
        Ok(())
    } else {
        Err(refusal)
    }
}

/// Rule — Completed attempts require a count and every reported count is within the admitted bound.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures effect_count_rule(completed, count, max, valid)))]
pub fn effect_count_valid(completed: bool, count: Option<i64>, max: i64) -> bool {
    match count {
        Some(value) => 0 <= value && value <= max,
        None => !completed,
    }
}

/// Rule — Collection bootstrap can continue only on a command error for an existing namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures existing_namespace_rule(command_code, allowed)))]
pub fn existing_namespace(command_code: Option<i32>) -> bool {
    command_code == Some(48)
}

/// Rule — A lease must use the current envelope, a nonnegative fence and typed custody fields.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures lease_record_rule(schema, kind, fence, holder_is_text, timestamps_are_dates, only_lease_fields, admitted)))]
pub fn lease_record_admitted(
    schema: Option<i64>,
    kind: Option<&str>,
    fence: Option<i64>,
    holder_is_text: bool,
    timestamps_are_dates: bool,
    only_lease_fields: bool,
) -> bool {
    schema == Some(1)
        && matches!(kind, Some(name) if name == "lease")
        && matches!(fence, Some(n) if n >= 0)
        && holder_is_text
        && timestamps_are_dates
        && only_lease_fields
}

/// Rule — A destructive barrier must name a 40-byte attempt, a positive fence and a known custody state.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures abort_custody_rule(attempt, fence, state, admitted)))]
pub fn abort_custody_admitted(
    attempt: Option<(usize, bool)>,
    fence: Option<i64>,
    state: Option<&str>,
) -> bool {
    attempt == Some((40, true))
        && matches!(fence, Some(n) if n > 0)
        && matches!(state, Some(name) if name == "pending" || name == "draining" || name == "settled")
}

/// Rule — Ordinary claims and completions require an absent or settled barrier.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ordinary_barrier_rule(observed, allowed)))]
pub fn ordinary_barrier_allows(observed: Option<Option<&str>>) -> bool {
    match observed {
        None => true,
        Some(Some(state)) => state == "settled",
        Some(None) => false,
    }
}

/// Rule — Register an abort only for the exact successor of a supplied predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures abort_registration_rule(previous, current, result)))]
pub fn claim_abort_registration(previous: Option<i64>, current: i64) -> super::Result<bool> {
    match previous {
        None => Ok(false),
        Some(fence) if next_fence_matches(fence, current) => Ok(true),
        Some(_) => Err("abort predecessor changed; reconcile before retry"),
    }
}

/// Rule — Reconcile only at the transaction's exact operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_time_rule(operation_time, result)))]
pub fn require_reconciliation_time<T>(operation_time: Option<T>) -> super::Result<T> {
    match operation_time {
        Some(time) => Ok(time),
        None => Err("migration commit has no reconciliation time"),
    }
}

/// Rule — Only migration manifest envelope and completion fields may appear.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures manifest_field_rule(field, allowed)))]
pub fn manifest_field_allowed(field: &str) -> bool {
    field == "_id"
        || field == "schema"
        || field == "kind"
        || field == "migration"
        || field == "checksum"
        || field == "completed"
        || field == "completion_attempt"
}

/// Rule — A manifest must use the current envelope and match the requested migration exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures manifest_identity_rule(schema, kind, migration, checksum, expected_migration, expected_checksum, only_manifest_fields, admitted)))]
pub fn manifest_identity_admitted(
    schema: Option<i64>,
    kind: Option<&str>,
    migration: Option<&str>,
    checksum: Option<&str>,
    expected_migration: &str,
    expected_checksum: &str,
    only_manifest_fields: bool,
) -> bool {
    schema == Some(1)
        && matches!(kind, Some(name) if name == "manifest")
        && matches!(migration, Some(name) if name == expected_migration)
        && matches!(checksum, Some(value) if checksum_matches(value, expected_checksum))
        && only_manifest_fields
}

/// Rule — Report only known attempt outcomes and mark the completed outcome for count validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_outcome_rule(outcome, result)))]
pub fn read_attempt_outcome(outcome: Option<&str>) -> super::Result<(&str, bool)> {
    let Some(outcome) = outcome else {
        return Err("migration outcome malformed");
    };
    let completed = outcome == "completed";
    if completed || outcome == "running" || outcome == "failed" {
        Ok((outcome, completed))
    } else {
        Err("migration outcome unknown")
    }
}

/// Rule — The destructive barrier must carry the exact current envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures abort_barrier_envelope_rule(fields, key, schema, kind, admitted)))]
pub fn abort_barrier_envelope_admitted(
    fields: usize,
    key: Option<&str>,
    schema: Option<i64>,
    kind: Option<&str>,
) -> bool {
    fields == 8
        && matches!(key, Some(name) if name == super::abort::BARRIER)
        && schema == Some(1)
        && matches!(kind, Some(name) if name == "index_abort")
}

/// Rule — Only the migration runner envelope, ownership and timing fields may appear.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures lease_field_rule(field, allowed)))]
pub fn lease_field_allowed(field: &str) -> bool {
    field == "_id"
        || field == "schema"
        || field == "kind"
        || field == "fence"
        || field == "holder"
        || field == "expires_at"
        || field == "acquired_at"
}
