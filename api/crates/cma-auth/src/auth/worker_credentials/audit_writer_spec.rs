verus! {

pub open spec fn audit_grant_rule(audit: bool, required: Option<&'static str>) -> bool {
    match required {
        Some(grant) => audit && grant@ == "cma:gateway:audit:write"@,
        None => !audit,
    }
}

pub open spec fn required_grant_present(
    names: Seq<String>,
    required: Option<&str>,
    allowed: bool,
) -> bool {
    allowed == match required {
        None => true,
        Some(permission) =>
            exists |i: int| 0 <= i < names.len() && (#[trigger] names[i])@ == permission@,
    }
}

}
