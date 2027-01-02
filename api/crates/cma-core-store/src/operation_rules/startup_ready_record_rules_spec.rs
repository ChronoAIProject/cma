verus! {

#[verifier::prophetic]
pub open spec fn startup_ready_open_record_result<T, F: FnOnce(T, T) -> bool>(
    expected: ReadyOpenIdentity<'_>, observed: ReadyOpenIdentity<'_>, provenance: (T, Option<T>), compare: F,
    expected_digest: &str, observed_digest: Option<&str>, result: ReadyOpenCheck,
) -> bool {
    let same_provenance = provenance.1 matches Some(observed_provenance)
        && ready_compares(compare, (provenance.0, observed_provenance));
    let matching = same_provenance
        && (expected.key@, expected.agent@, expected.workspace@, expected.worktree@, expected.base@)
            == (observed.key@, observed.agent@, observed.workspace@, observed.worktree@, observed.base@);
    let exact = observed_digest matches Some(digest) && digest@ == expected_digest@;
    &&& (result is ReadDigest <==> matching && observed_digest is None)
    &&& (result is Exact <==> matching && exact)
    &&& (result is Refuse <==> !matching || observed_digest is Some && !exact)
}

pub open spec fn startup_ready_timestamp_source_result(
    current: Option<u64>, proposed: Option<u64>, result: ReadyTimestamp,
) -> bool {
    let current_is_later = current matches Some(current)
        && (proposed is None || (proposed matches Some(proposed) && proposed < current));
    &&& (result is Current <==> current_is_later)
    &&& (result is Proposed <==> !current_is_later)
}

#[verifier::prophetic]
pub open spec fn startup_ready_log_pair_result<T, F: FnOnce(T, T) -> bool>(
    entries: (T, T), compare: F, recorded_second: u64, current_head: u64, result: bool,
) -> bool {
    let exact_entries = ready_compares(compare, entries);
    result <==> exact_entries && recorded_second <= current_head
}

pub open spec fn startup_ready_row_write_result(
    matched_rows: u64, segmented: Option<bool>, result: ReadyRowWrite,
) -> bool {
    &&& (result is Superseded <==> matched_rows != 1)
    &&& (result is ReadLogFormat <==> matched_rows == 1 && segmented is None)
    &&& (result is Legacy <==> matched_rows == 1 && (segmented matches Some(value) && !value))
    &&& (result is Segmented <==> matched_rows == 1 && (segmented matches Some(value) && value))
}

#[verifier::prophetic]
pub open spec fn ready_comparison_bound<T, F: FnOnce(T, T) -> bool>(
    expected: Option<T>, observed: Option<T>, compare: F,
) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => {
            let pair = (expected, observed);
            &&& compare.requires(pair)
            &&& forall |left: bool, right: bool|
                #[trigger] compare.ensures(pair, left) && #[trigger] compare.ensures(pair, right) ==> left == right
        },
        _ => expected is None || observed is None,
    }
}

#[verifier::prophetic]
pub open spec fn ready_record_equality_result<T, F: FnOnce(T, T) -> bool>(
    expected: Option<T>, observed: Option<T>, compare: F, result: bool,
) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => compare.ensures((expected, observed), result),
        _ => result == (expected.is_none() && observed.is_none()),
    }
}

/// The comparison says that both are the same.
#[verifier::prophetic]
pub open spec fn ready_compares<T, F: FnOnce(T, T) -> bool>(compare: F, pair: (T, T)) -> bool {
    exists |answer: bool| #[trigger] compare.ensures(pair, answer) && answer
}

#[verifier::prophetic]
pub open spec fn startup_parents_match_result<R, H, RuntimeEq, HomeEq>(
    current: StartupParents<'_, R, H>, claimed: StartupParents<'_, R, H>, scope: StartupParentScope,
    same_runtime: RuntimeEq, same_home: HomeEq, result: bool,
) -> bool
    where RuntimeEq: FnOnce(R, R) -> bool, HomeEq: FnOnce(H, H) -> bool,
{
    let exact_checkout = (current.commit is None && claimed.commit is None)
        || (current.commit matches Some(current) && (claimed.commit matches Some(claimed) && current@ == claimed@));
    let exact_home = (current.home is None && claimed.home is None)
        || (current.home matches Some(current) && (claimed.home matches Some(claimed) && ready_compares(same_home, (current, claimed))));
    result <==> {
        &&& (current.sandbox@, current.sandbox_created_at@, current.generation_high_water,
             current.workspace@, current.workspace_name@, current.workspace_created_at@,
             current.sandbox_fence, current.workspace_fence)
            == (claimed.sandbox@, claimed.sandbox_created_at@, claimed.generation_high_water,
                claimed.workspace@, claimed.workspace_name@, claimed.workspace_created_at@,
                claimed.sandbox_fence, claimed.workspace_fence)
        &&& (current.runtime matches Some(current) && (claimed.runtime matches Some(claimed) && ready_compares(same_runtime, (current, claimed))))
        &&& exact_home
        &&& (scope is Identity || exact_checkout)
    }
}

}
