verus! {

pub open spec fn stored_outbox_fence_rule(
    stored: Option<i64>,
    expected: i64,
    result: Result<(), FenceRefusal>,
) -> bool {
    let numeric = stored.is_some() && stored.unwrap() >= 0;
    match result {
        Ok(()) => numeric && stored == Some(expected),
        Err(FenceRefusal::Stale) => numeric && stored != Some(expected),
        Err(FenceRefusal::Invalid) => !numeric,
    }
}

pub open spec fn stored_admitted_fence_rule(
    stored: Option<i64>,
    current: i64,
    expected: i64,
    result: bool,
) -> bool {
    result <==> (stored == Some(expected) || (stored.is_none() && current == expected))
}

pub open spec fn stored_lease_document_rule<T>(lease: LeaseDocument<T>, result: Result<T, LeaseDocumentRefusal>) -> bool {
    match result {
        Ok(document) => lease == LeaseDocument::Document(document),
        Err(LeaseDocumentRefusal::Superseded) => lease is Absent,
        Err(LeaseDocumentRefusal::Invalid) => lease is Malformed,
    }
}

pub open spec fn stored_origin_field_rule(actual: Option<&str>, expected: &str, matches: bool) -> bool {
    matches <==> (actual is Some && actual.unwrap()@ == expected@)
}

pub open spec fn stored_outbox_status_rule(text: &str, status: Option<OutboxStatus>) -> bool {
    match status {
        Some(OutboxStatus::GuardPending) => text@ == "guard_pending"@,
        Some(OutboxStatus::Pending) => text@ == "pending"@,
        Some(OutboxStatus::Settled) => text@ == "settled"@,
        Some(OutboxStatus::DeadLetter) => text@ == "dead_letter"@,
        None => text@ != "guard_pending"@ && text@ != "pending"@ && text@ != "settled"@ && text@ != "dead_letter"@,
    }
}

pub open spec fn stored_numeric_field_rule(field: StoredNumeric, result: Option<Option<i64>>) -> bool {
    match field {
        StoredNumeric::Missing => result == Some(None),
        StoredNumeric::Int32(value) => result == Some(Some(value as i64)),
        StoredNumeric::Int64(value) => result == Some(Some(value)),
        StoredNumeric::Invalid => result is None,
    }
}

pub open spec fn stored_signed_fence_rule(fence: u64, signed: Option<i64>) -> bool {
    match signed {
        Some(signed) => signed >= 0 && signed as int == fence as int,
        None => fence > i64::MAX as u64,
    }
}

pub open spec fn stored_identity_subset_rule(fields: &[Option<bool>], exact: bool) -> bool {
    exact <==> (forall|i: int| 0 <= i < fields@.len() ==> #[trigger] fields@[i] == Some(true))
}

pub open spec fn stored_due_floor_rule<A, R, D>(
    attempt: StoredDue<A, R, D>, floor: i64, result: StoredDue<A, R, D>,
) -> bool {
    match (attempt, result) {
        (StoredDue::Retry(due, old), StoredDue::Retry(new_due, error)) =>
            new_due == if due >= floor { due } else { floor } && old == error,
        (StoredDue::Defer(due, old), StoredDue::Defer(new_due, anchor)) =>
            new_due == if due >= floor { due } else { floor } && old == anchor,
        (StoredDue::Unchanged(old), StoredDue::Unchanged(output)) => old == output,
        _ => false,
    }
}

}
