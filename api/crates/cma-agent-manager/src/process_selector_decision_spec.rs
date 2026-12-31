verus! {

pub open spec fn audit_subject_rule(raw: &str, trimmed: &str, has_control: bool, valid: bool) -> bool {
    valid == (1 <= raw.len() <= 256 && raw@ == trimmed@ && !has_control)
}

pub open spec fn suggestion_target_rule(raw: Seq<u8>, separator: Option<usize>) -> bool {
    let target = raw.len() == 73 && raw[36] == 44
        && crate::startup_gate_decision::sandbox_id_rule(raw.take(36), true)
        && crate::access_config_decision::exact_access_agent_id(raw.skip(37));
    match separator {
        Some(index) => target && index == 36,
        None => !target,
    }
}
}
