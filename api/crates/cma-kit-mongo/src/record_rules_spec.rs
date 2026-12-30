verus! {

pub open spec fn record_version_rule<T>(
    observed: StoredRecordVersion<T>,
    expected: i64,
    result: Result<(), StoredRecordVersion<T>>,
) -> bool {
    &&& (result is Ok) <==> match observed {
        StoredRecordVersion::Int32(version) => version as int == expected as int,
        StoredRecordVersion::Int64(version) => version == expected,
        _ => false,
    }
    &&& (result is Err) ==> result->Err_0 == observed
}

} // verus!
