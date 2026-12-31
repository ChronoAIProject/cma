verus! {

pub open spec fn codex_recovery_code_listed(code: &str) -> bool {
    exists |i: int| 0 <= i < PROVIDER_CODES@.len() && (#[trigger] PROVIDER_CODES@[i])@ == code@
}

pub open spec fn codex_recovery_redaction_rule(raw: Option<&str>, result: &str) -> bool {
    match raw {
        Some(code) => {
            if codex_recovery_code_listed(code) {
                result@ == code@
            } else {
                result == "unknown_code"
            }
        },
        None => result == "missing_or_invalid_code",
    }
}

}
