verus! {

pub open spec fn cursor_rule(
    signed: bool,
    snapshot: bool,
    strict: bool,
    result: Option<&str>,
) -> bool {
    match result {
        None => signed || (!snapshot && !strict),
        Some(reason) => !signed && (
            (snapshot && reason@ == "CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED"@)
            || (!snapshot && strict && reason@ == "CHRONO_USAGE_STRICT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED"@)
        ),
    }
}

}
