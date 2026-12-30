verus! {

pub open spec fn migration_position_rule(ids: &[&str], requested: &str, found: Option<usize>) -> bool {
    match found {
        Some(index) => index < ids@.len() && ids@[index as int]@ == requested@
            && forall |i: int| 0 <= i < index ==> #[trigger] ids@[i]@ != requested@,
        None => forall |i: int| 0 <= i < ids@.len() ==> #[trigger] ids@[i]@ != requested@,
    }
}

pub open spec fn checksum_matches_rule(supplied: &str, expected: &str, matches: bool) -> bool {
    matches == (supplied@ == expected@)
}

pub open spec fn completion_state_rule(
    completed: Option<bool>, receipt: Receipt, result: Result<bool, &'static str>,
) -> bool {
    &&& (result == Ok(false)) == (completed == Some(false) && receipt is Missing)
    &&& (result == Ok(true)) == (completed == Some(true) && receipt is Text)
    &&& (result == Err("migration completion malformed")) == (completed is None)
    &&& (result == Err("migration completion receipt missing or premature"))
        == (completed is Some && !(completed == Some(false) && receipt is Missing)
            && !(completed == Some(true) && receipt is Text))
}

pub open spec fn next_fence_matches_rule(previous: i64, claimed: i64, valid: bool) -> bool {
    valid == (claimed as int == previous as int + 1)
}

pub open spec fn require_one_match_rule<E>(count: u64, refusal: E, result: Result<(), E>) -> bool {
    result == if count == 1 { Ok(()) } else { Err(refusal) }
}

pub open spec fn effect_count_rule(completed: bool, count: Option<i64>, max: i64, valid: bool) -> bool {
    valid == ((count is None && !completed)
        || exists|value: i64| count == Some(value) && 0 <= value <= max)
}

pub open spec fn existing_namespace_rule(command_code: Option<i32>, allowed: bool) -> bool {
    allowed == (command_code == Some(48i32))
}


pub open spec fn lease_record_rule(
    schema: Option<i64>, kind: Option<&str>, fence: Option<i64>, holder_is_text: bool,
    timestamps_are_dates: bool, only_lease_fields: bool, admitted: bool,
) -> bool {
    admitted == (
        schema == Some(1i64)
        && kind is Some && (kind->0)@ == "lease"@
        && fence is Some && fence->0 >= 0
        && holder_is_text && timestamps_are_dates && only_lease_fields
    )
}

pub open spec fn abort_custody_rule(
    attempt: Option<(usize, bool)>, fence: Option<i64>, state: Option<&str>, admitted: bool,
) -> bool {
    admitted == (
        attempt == Some((40usize, true))
        && fence is Some && fence->0 > 0
        && state is Some && seq!["pending"@, "draining"@, "settled"@].contains((state->0)@)
    )
}

pub open spec fn ordinary_barrier_rule(observed: Option<Option<&str>>, allowed: bool) -> bool {
    allowed == (observed is None
        || (observed is Some && (observed->0) is Some && ((observed->0)->0)@ == "settled"@))
}

pub open spec fn abort_registration_rule(
    previous: Option<i64>, current: i64, result: super::Result<bool>,
) -> bool {
    result == match previous {
        None => Ok(false),
        Some(fence) if current as int == fence as int + 1 => Ok(true),
        Some(_) => Err("abort predecessor changed; reconcile before retry"),
    }
}

pub open spec fn reconciliation_time_rule<T>(operation_time: Option<T>, result: super::Result<T>) -> bool {
    result == match operation_time {
        Some(time) => Ok(time),
        None => Err("migration commit has no reconciliation time"),
    }
}


pub open spec fn manifest_field_rule(field: &str, allowed: bool) -> bool {
    allowed == seq!["_id"@, "schema"@, "kind"@, "migration"@, "checksum"@,
        "completed"@, "completion_attempt"@].contains(field@)
}

pub open spec fn manifest_identity_rule(
    schema: Option<i64>,
    kind: Option<&str>,
    migration: Option<&str>,
    checksum: Option<&str>,
    expected_migration: &str,
    expected_checksum: &str,
    only_manifest_fields: bool,
    admitted: bool,
) -> bool {
    admitted == (
        schema == Some(1i64) && kind is Some && (kind->0)@ == "manifest"@
        && migration is Some && (migration->0)@ == expected_migration@
        && checksum is Some && (checksum->0)@ == expected_checksum@
        && only_manifest_fields
    )
}

pub open spec fn attempt_outcome_rule(
    outcome: Option<&str>,
    result: super::Result<(&str, bool)>,
) -> bool {
    match outcome {
        None => result == Err("migration outcome malformed"),
        Some(name) => if seq!["running"@, "completed"@, "failed"@].contains(name@) {
            result == Ok((name, name@ == "completed"@))
        } else {
            result == Err("migration outcome unknown")
        },
    }
}


pub open spec fn abort_barrier_envelope_rule(
    fields: usize,
    key: Option<&str>,
    schema: Option<i64>,
    kind: Option<&str>,
    admitted: bool,
) -> bool {
    admitted == (
        fields == 8 && key is Some && (key->0)@ == "destructive_ddl"@ && schema == Some(1i64)
        && kind is Some && (kind->0)@ == "index_abort"@
    )
}

pub open spec fn lease_field_rule(field: &str, allowed: bool) -> bool {
    allowed == seq!["_id"@, "schema"@, "kind"@, "fence"@, "holder"@,
        "expires_at"@, "acquired_at"@].contains(field@)
}

} // verus!
