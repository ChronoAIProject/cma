use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn delivery_cursor_rule(after: &str, result: Option<&str>) -> bool {
    &&& (result.is_none() <==> after.spec_bytes().len() == 0)
    &&& (result matches Some(cursor) ==> cursor == after)
}

pub open spec fn measured_delivery_fields_rule(
    version: Option<i64>, stream_valid: bool, source_valid: bool, accepted: bool,
) -> bool {
    accepted <==> version == Some(1) && stream_valid && source_valid
}

}
