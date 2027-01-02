verus! {

#[verifier::prophetic]
pub open spec fn startup_ready_open_record_result<T, F: FnOnce(T, T) -> bool>(
    expected: ReadyOpenIdentity<'_>, observed: ReadyOpenIdentity<'_>, provenance: (T, Option<T>), compare: F,
    expected_digest: &str, observed_digest: Option<&str>, result: ReadyOpenCheck,
) -> bool {
    match provenance.1 {
        None => result is Refuse,
        Some(observed_provenance) => exists |same: bool|
            #[trigger] compare.ensures((provenance.0, observed_provenance), same)
                && ready_open_answer(same, expected, observed, expected_digest, observed_digest, result),
    }
}

/// The answer once the comparison of the two provenances has spoken.
pub open spec fn ready_open_answer(
    same: bool, expected: ReadyOpenIdentity<'_>, observed: ReadyOpenIdentity<'_>,
    expected_digest: &str, observed_digest: Option<&str>, result: ReadyOpenCheck,
) -> bool {
    let matching = same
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
    exists |same: bool| #[trigger] compare.ensures(entries, same)
        && (result <==> same && current_head >= recorded_second)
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

#[verifier::prophetic]
pub open spec fn startup_parents_match_result<R, H, RuntimeEq, HomeEq>(
    current: StartupParents<'_, R, H>, claimed: StartupParents<'_, R, H>, scope: StartupParentScope,
    same_runtime: RuntimeEq, same_home: HomeEq, result: bool,
) -> bool
    where RuntimeEq: FnOnce(R, R) -> bool, HomeEq: FnOnce(H, H) -> bool,
{
    let exact_checkout = (current.commit is None && claimed.commit is None)
        || (current.commit matches Some(current) && (claimed.commit matches Some(claimed) && current@ == claimed@));
    let same_parent = (current.sandbox@, current.sandbox_created_at@, current.generation_high_water,
        current.workspace@, current.workspace_name@, current.workspace_created_at@,
        current.sandbox_fence, current.workspace_fence)
        == (claimed.sandbox@, claimed.sandbox_created_at@, claimed.generation_high_water,
            claimed.workspace@, claimed.workspace_name@, claimed.workspace_created_at@,
            claimed.sandbox_fence, claimed.workspace_fence);
    let comparable = current.runtime is Some && claimed.runtime is Some
        && (current.home is Some <==> claimed.home is Some);
    if same_parent && comparable && (scope is Identity || exact_checkout) {
        exists |runtime: bool|
            #[trigger] same_runtime.ensures((current.runtime->Some_0, claimed.runtime->Some_0), runtime)
                && (if !runtime { !result } else {
                    match (current.home, claimed.home) {
                        (Some(home), Some(original)) => same_home.ensures((home, original), result),
                        _ => result,
                    }
                })
    } else {
        !result
    }
}


pub open spec fn startup_ready_decoded_record_result<T, E>(
    observed: Option<Result<T, E>>, result: Option<T>,
) -> bool {
    match observed {
        Some(Ok(value)) => result == Some(value),
        None | Some(Err(_)) => result is None,
    }
}

pub open spec fn startup_ready_bson_log_head_result(
    raw: Option<Option<i64>>, result: super::startup_readback_rules::ReadyLogHead,
) -> bool {
    match raw {
        None => result is Missing,
        Some(None) => result is Invalid,
        Some(Some(value)) => result matches super::startup_readback_rules::ReadyLogHead::Recorded(recorded) && recorded == value,
    }
}

}
