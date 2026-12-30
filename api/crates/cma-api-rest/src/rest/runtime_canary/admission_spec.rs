verus! {

pub open spec fn runtime_operator_rule<T>(
    may_configure: bool,
    request: Option<T>,
    result: Result<T, CanaryRefusal>,
) -> bool {
    &&& (!may_configure ==> result == Err(CanaryRefusal::Forbidden))
    &&& (may_configure && request.is_none() ==> result == Err(CanaryRefusal::Invalid))
    &&& (may_configure && request.is_some() ==> result == Ok(request.unwrap()))
}

}
