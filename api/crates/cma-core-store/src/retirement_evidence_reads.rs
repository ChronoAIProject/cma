//! Decisions over the observations read while preparing a retirement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("retirement_evidence_reads_spec.rs");

/// Select the first matching row, or return the first error reached before a match.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall|row: &T| matches_row.requires((row,)),
        crate::lifecycle_execution::agent_rules::single_result(matches_row),
    ensures first_matching_evidence_result(rows@, matches_row, result),
))]
pub fn first_matching_evidence<T, E>(
    rows: &[T],
    matches_row: impl Fn(&T) -> Result<bool, E>,
) -> Result<Option<usize>, E> {
    let mut next = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            next <= rows@.len(),
            forall|row: &T| matches_row.requires((row,)),
            all_evidence_missed(rows@, matches_row, next as int),
        decreases rows@.len() - next
    ))]
    while next < rows.len() {
        match matches_row(&rows[next]) {
            Ok(true) => {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(matches_row.ensures((&rows@[next as int],), Ok(true)));
                }
                return Ok(Some(next));
            }
            Ok(false) => {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert forall|i: int| 0 <= i < next as int + 1 implies
                        matches_row.ensures((&(#[trigger] rows@[i]),), Ok(false)) by {
                        if i < next as int {
                            assert(matches_row.ensures((&rows@[i],), Ok(false)));
                        }
                    }
                }
            }
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(matches_row.ensures((&rows@[next as int],), Err(error)));
                    assert(exists|index: int| 0 <= index < rows@.len()
                        && all_evidence_missed(rows@, matches_row, index)
                        && matches_row.ensures((&(#[trigger] rows@[index]),), Err(error)));
                }
                return Err(error);
            }
        }
        next += 1;
    }
    Ok(None)
}

/// Retry transient start errors within the existing budget, otherwise return the original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_cleanup_start_result(observed, has_retry, result),
))]
pub fn retirement_cleanup_start<S, E>(
    observed: Result<S, (bool, E)>,
    has_retry: bool,
) -> Result<Option<S>, E> {
    match observed {
        Ok(session) => Ok(Some(session)),
        Err((true, _)) if has_retry => Ok(None),
        Err((_, error)) => Err(error),
    }
}

/// Keep absent child fences on the existing reread path and refuse negative values.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_child_fence_number_result(observed, invalid, result),
))]
pub fn retirement_child_fence_number<E>(
    observed: Option<i64>,
    invalid: E,
) -> Result<Option<u64>, E> {
    match observed {
        Some(value) if value >= 0 => Ok(Some(value as u64)),
        Some(_) => Err(invalid),
        None => Ok(None),
    }
}

/// Recognize only the exact original evidence of an adopted Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_pool_claim_adoption_result(observed, adopted, result),
))]
pub fn retirement_pool_claim_adoption(observed: Option<&str>, adopted: &str) -> bool {
    matches!(observed, Some(evidence) if evidence == adopted)
}
