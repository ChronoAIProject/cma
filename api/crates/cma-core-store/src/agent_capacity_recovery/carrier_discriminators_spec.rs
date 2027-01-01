verus! {

pub open spec fn recovery_work_version_rule(version: Option<i32>, allowed: bool) -> bool {
    allowed == (version == Some(1))
}

pub open spec fn recovery_work_phase_rule(phase: &str, allowed: bool) -> bool {
    let known = Set::empty().insert("admitted"@).insert("attaching"@).insert("completed"@).insert("superseded"@);
    allowed == known.contains(phase@)
}

pub open spec fn recovery_result_digest_shape_rule(bytes: Option<usize>, allowed: bool) -> bool {
    allowed == (bytes matches Some(length) && length == 32)
}

pub open spec fn recovery_open_step_rule(step: &str, allowed: bool) -> bool {
    allowed == (step@ == "open_conversation"@)
}

}
