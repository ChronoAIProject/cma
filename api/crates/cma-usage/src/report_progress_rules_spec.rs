verus! {

pub open spec fn progress_decode_rule(has_record_field: bool, decode: bool) -> bool {
    decode <==> has_record_field
}

pub open spec fn progress_read_rule<T>(
    has_record_field: bool, decoded: Option<Result<T>>, empty: T, result: Result<T>,
) -> bool {
    &&& !has_record_field ==> result == Ok(empty)
    &&& has_record_field && decoded.is_none() ==> result == Err(MetricsError::Unavailable)
    &&& has_record_field && decoded.is_some() ==> decoded == Some(result)
}

pub open spec fn progress_write_rule(matched: u64, result: Result<()>) -> bool {
    &&& (result is Ok <==> matched == 1)
    &&& (result is Err ==> result->Err_0 is Unavailable)
}

pub open spec fn binding_timestamp_rule(value: i64, result: u64) -> bool {
    &&& (value >= 0 ==> result as int == value as int)
    &&& (value < 0 ==> result as int == value as int + 18446744073709551616)
}

}
