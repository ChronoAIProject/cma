verus! {

pub(super) open spec fn empty_receipt_rule(
    method: &str, has_id: bool, has_result: bool, has_error: bool,
    active: &str, actual: &str, kind: &str, result: bool,
) -> bool {
    result == (method@ == "session/update"@ && !has_id && !has_result && !has_error
        && actual@ != ""@ && actual@ != active@
        && (kind@ == "session_info_update"@ || kind@ == "usage_update"@))
}

}
