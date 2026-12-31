use cma_kit_mongo::{record_version, StoredRecordVersion};

verus! {

pub fn check_record_version(observed: StoredRecordVersion<u64>, expected: i64) {
    let ghost original = observed;
    let result = record_version(observed, expected);
    assert((result is Err) ==> result->Err_0 == original); // checks record_version_rule as record-version with check_record_version in record_envelope::record_envelope_keeps_version_and_error_precedence
    let narrow = record_version(StoredRecordVersion::<u64>::Int32(-3), -3);
    let wide = record_version(StoredRecordVersion::<u64>::Int64(i64::MAX), i64::MAX);
    let mismatch = record_version(StoredRecordVersion::<u64>::Int64(4), 3);
    let missing = record_version(StoredRecordVersion::<u64>::Missing, 3);
    let wrong_type = record_version(StoredRecordVersion::Other(3u64), 3);
    assert(narrow is Ok && wide is Ok);
    assert(mismatch == Err(StoredRecordVersion::Int64(4)));
    assert(missing == Err(StoredRecordVersion::Missing));
    assert(wrong_type == Err(StoredRecordVersion::Other(3u64)));
}

} // verus!
