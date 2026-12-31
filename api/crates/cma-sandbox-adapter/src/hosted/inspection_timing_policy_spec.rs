verus! {
pub open spec fn inspection_trace_fields_rule(result: Option<bool>, fields: (bool, bool)) -> bool {
    &&& (fields.0 <==> result is Some)
    &&& (fields.1 <==> result == Some(true))
}
}
