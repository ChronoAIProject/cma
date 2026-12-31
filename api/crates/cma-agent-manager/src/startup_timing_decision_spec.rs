verus! {

pub open spec fn phase_item_count_rule(count: Option<usize>, fields: (usize, bool)) -> bool {
    match count {
        None => fields == (0usize, false),
        Some(value) => fields == (value, true),
    }
}

pub open spec fn scope_warning_rule(mode: &str, origin_enabled: bool, warn: bool) -> bool {
    warn <==> origin_enabled && mode@ == "disabled"@
}

pub open spec fn phase_progress_rule(outcome: &str, progress: bool) -> bool {
    progress == (outcome@ == "ok"@)
}

pub open spec fn phase_drop_rule(finished: bool, label: Option<&str>) -> bool {
    match label {
        None => finished,
        Some(label) => !finished && label@ == "cancelled"@,
    }
}

pub open spec fn phase_completion_rule(success: bool, label: &str) -> bool {
    label@ == if success { "ok"@ } else { "error"@ }
}
}
