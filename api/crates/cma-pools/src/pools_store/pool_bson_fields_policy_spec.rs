verus! {

pub open spec fn pool_signed_bson_field_rule(
    value: u64, field: &str, result: Result<i64, PoolBsonFieldError>,
) -> bool {
    &&& (result is Ok) <==> value as int <= i64::MAX as int
    &&& (result matches Ok(number) ==> number as int == value as int)
    &&& (result matches Err(error) ==> error.0@ == field@)
}

pub open spec fn pool_unsigned_bson_field_rule(
    value: i64, field: &str, result: Result<u64, PoolBsonFieldError>,
) -> bool {
    &&& (result is Ok) <==> value as int >= 0
    &&& (result matches Ok(number) ==> number as int == value as int)
    &&& (result matches Err(error) ==> error.0@ == field@)
}

}
