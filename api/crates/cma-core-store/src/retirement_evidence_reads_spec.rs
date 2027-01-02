verus! {

#[verifier::prophetic]
pub open spec fn all_evidence_missed<T, E, F: Fn(&T) -> Result<bool, E>>(
    rows: Seq<T>, matches_row: F, before: int,
) -> bool {
    forall|i: int| 0 <= i < before ==>
        matches_row.ensures((&(#[trigger] rows[i]),), Ok(false))
}

#[verifier::prophetic]
pub open spec fn first_matching_evidence_result<T, E, F: Fn(&T) -> Result<bool, E>>(
    rows: Seq<T>, matches_row: F, result: Result<Option<usize>, E>,
) -> bool {
    match result {
        Ok(None) => all_evidence_missed(rows, matches_row, rows.len() as int),
        Ok(Some(index)) => (index as int) < rows.len()
            && all_evidence_missed(rows, matches_row, index as int)
            && matches_row.ensures((&rows[index as int],), Ok(true)),
        Err(error) => exists|index: int| 0 <= index < rows.len()
            && all_evidence_missed(rows, matches_row, index)
            && matches_row.ensures((&(#[trigger] rows[index]),), Err(error)),
    }
}

pub open spec fn retirement_cleanup_start_result<S, E>(
    observed: Result<S, (bool, E)>, has_retry: bool, result: Result<Option<S>, E>,
) -> bool {
    match observed {
        Ok(session) => result == Ok(Some(session)),
        Err((transient, error)) if transient && has_retry => result == Ok(None),
        Err((_, error)) => result == Err(error),
    }
}


pub open spec fn retirement_child_fence_number_result<E>(
    observed: Option<i64>, invalid: E, result: Result<Option<u64>, E>,
) -> bool {
    match observed {
        Some(value) if value >= 0 => result == Ok(Some(value as u64)),
        Some(_) => result == Err(invalid),
        None => result == Ok(None),
    }
}


pub open spec fn retirement_pool_claim_adoption_result(
    observed: Option<&str>, adopted: &str, result: bool,
) -> bool {
    result <==> (observed matches Some(evidence) && evidence@ == adopted@)
}

}
