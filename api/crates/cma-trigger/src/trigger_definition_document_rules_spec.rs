verus! {

pub open spec fn archive_projection_result(
    observed: StoredNullable<&str>, expected: Option<&str>, matches: bool,
) -> bool {
    matches == match observed {
        StoredNullable::Missing | StoredNullable::Null => expected is None,
        StoredNullable::Value(value) => expected is Some && value@ == expected->0@,
        StoredNullable::InvalidType => false,
    }
}

pub open spec fn publisher_tombstone_result(
    deleted: bool, owner: &str, deleted_account: &str, version: Option<i64>, accepted: bool,
) -> bool {
    accepted == (!deleted || owner@ == deleted_account@ && version is Some && version->0 >= 1)
}

pub open spec fn revision_fence_result(
    flag: RevisionFenceFlag, time: RevisionFenceTime, result: Option<bool>,
) -> bool {
    let fenced = flag is Enabled && time is DateTime;
    let unfenced = (flag is Missing || flag is Disabled) && time is Missing;
    &&& (result == Some(true)) == fenced
    &&& (result == Some(false)) == unfenced
    &&& (result is None) == (!fenced && !unfenced)
}
}
