verus! {

/// Return the exact retirement lease when one was decoded. Evidence needs a
/// retirement lease, and a retired row cannot carry a different operation.
pub open spec fn erasure_retirement_lease_rule<L>(
    operation: Option<ObservedOperation<L>>,
    retired: bool,
    evidence: RetirementEvidence,
    result: Result<Option<L>, ()>,
) -> bool {
    let has_evidence = evidence.seal || evidence.debt_groups
        || evidence.no_effect_proofs || evidence.preemption;
    if let Some(ObservedOperation::Retirement(lease)) = operation {
        result == Ok(Some(lease))
    } else if has_evidence || (retired && operation is Some) {
        result == Err(())
    } else {
        result == Ok(None)
    }
}

/// Both finality and a clear work lease are required to let the row through.
pub open spec fn erasure_retired_work_rule(
    retired: bool, expiry: Option<Option<i64>>, now: Option<i64>, blocks: bool,
) -> bool {
    let work_is_clear = expiry is None
        || (expiry matches Some(Some(end)) && now matches Some(current) && end <= current);
    blocks <==> !(retired && work_is_clear)
}

pub open spec fn erasure_retirement_parent_revision_rule<T>(
    stored: Option<T>, expected: u64, revision: Option<(T, i64)>,
) -> bool {
    match revision {
        Some((value, signed)) => stored == Some(value) && signed as int == expected as int,
        None => stored is None || expected > i64::MAX as u64,
    }
}

}
