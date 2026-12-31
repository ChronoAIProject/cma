verus! {
pub open spec fn title_custody_payload_rule<T>(current: bool, value: T, result: Option<T>) -> bool {
    &&& result.is_some() == current
    &&& current ==> result == Some(value)
}
}
