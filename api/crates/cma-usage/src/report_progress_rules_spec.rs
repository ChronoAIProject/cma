verus! {

pub open spec fn progress_read_rule<T>(
    record: Option<Result<T>>, empty: T, result: Result<T>,
) -> bool {
    &&& (record.is_none() ==> result == Ok(empty))
    &&& (record.is_some() ==> record == Some(result))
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
