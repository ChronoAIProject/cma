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
