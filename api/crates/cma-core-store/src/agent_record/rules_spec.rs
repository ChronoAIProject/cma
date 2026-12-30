verus! {
pub open spec fn exact_shard_projection(stored: StoredNumber, bucket: u16, valid: bool) -> bool {
    valid <==> stored == StoredNumber::Missing || stored == StoredNumber::Signed(bucket as i64)
}

pub open spec fn exact_signed_mirror(stored: StoredNumber, expected: Option<i64>, valid: bool) -> bool {
    valid <==> stored == match expected {
        None => StoredNumber::Null,
        Some(value) => StoredNumber::Signed(value),
    }
}
}
