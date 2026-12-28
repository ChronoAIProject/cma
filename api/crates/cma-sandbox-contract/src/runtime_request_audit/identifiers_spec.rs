verus! {
pub open spec fn optional_workspace_audit_id(input: Option<&str>, result: Option<&str>) -> bool {
    match input {
        Some(text) if text@.len() != 0 =>
            result is Some && (result->Some_0)@ == text@,
        _ => result is None,
    }
}
}
