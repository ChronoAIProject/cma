verus! {

pub open spec fn startup_ready_open_record_result(
    expected: ReadyOpenIdentity<'_>, observed: ReadyOpenIdentity<'_>, same_provenance: bool,
    expected_digest: &str, observed_digest: Option<&str>, result: ReadyOpenCheck,
) -> bool {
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

pub open spec fn startup_ready_log_pair_result(exact_entries: bool, recorded_second: u64, current_head: u64, result: bool) -> bool {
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

}
