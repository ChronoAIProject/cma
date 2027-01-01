verus! {

pub open spec fn lifecycle_receipt_fields_rule(
    limit: bool,
    error: Option<&str>,
    agent: Option<&str>,
    status_override: Option<u16>,
    result: Option<(&'static str, u16)>,
) -> bool {
    if limit || error.is_some() {
        &&& result.is_some()
        &&& result.unwrap().0@ == "failed"@
        &&& result.unwrap().1 == (if status_override.is_some() { status_override.unwrap() } else if limit { 429u16 } else { 409u16 })
    } else if agent.is_some() {
        &&& result.is_some()
        &&& result.unwrap().0@ == "ready"@
        &&& result.unwrap().1 == (if status_override.is_some() { status_override.unwrap() } else { 200u16 })
    } else {
        result.is_none()
    }
}

pub open spec fn lifecycle_stored_status_rule(stored: i32, result: Option<u16>) -> bool {
    if 100 <= stored <= 999 {
        result.is_some() && result.unwrap() as int == stored as int
    } else {
        result.is_none()
    }
}

pub open spec fn lifecycle_preparation_lookup_rule(
    status: &str, recorded: Option<&str>, generic: &str, result: bool,
) -> bool {
    result <==> (status@ == "failed"@ && recorded.is_some() && recorded.unwrap()@ == generic@)
}

}
