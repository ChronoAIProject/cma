verus! {

pub open spec fn relay_public_refusal_code_rule(status: u16, code: &str) -> bool {
    match status {
        400 => code@ == "invalid_resource_operation"@,
        401 => code@ == "authentication_required"@,
        403 => code@ == "resource_forbidden"@,
        404 => code@ == "resource_not_found"@,
        405 => code@ == "method_not_allowed"@,
        409 => code@ == "resource_access_changed"@,
        429 => code@ == "share_capacity"@,
        _ => code@ == "resource_access_unavailable"@,
    }
}

}
