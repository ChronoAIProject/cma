use cma_kit_mongo::{record_version, stored_record, RecordRefusal, StoredRecordVersion};

verus! {

pub fn check_record_version(observed: StoredRecordVersion<u64>, expected: i64) {
    let ghost original = observed;
    let result = record_version(observed, expected);
    assert((result is Err) ==> result->Err_0 == original); // checks record_version_rule as record-version with check_record_version in bson_values::a_stored_version_counts_in_both_integer_widths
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

pub fn check_stored_record(record: Option<u64>, refusal: u8) {
    let old = stored_record::<u64, u8>(Err(refusal), record);
    let empty = stored_record::<u64, u8>(Ok(()), None);
    let found = stored_record::<u64, u8>(Ok(()), Some(7u64));
    let any = stored_record::<u64, u8>(Ok(()), record);
    assert(old == Err::<u64, _>(RecordRefusal::Version(refusal)) && empty == Err::<u64, _>(RecordRefusal::<u8>::MissingRecord) && found == Ok::<_, RecordRefusal<u8>>(7u64) && (any is Ok <==> record is Some)); // checks stored_record_rule as record-stored with check_stored_record in bson_values::a_stored_record_needs_its_exact_version_and_aggregate
}

} // verus!
