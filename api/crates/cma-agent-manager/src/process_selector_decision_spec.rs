use vstd::std_specs::iter::IteratorSpec;

verus! {

pub open spec fn audit_control(ch: char) -> bool {
    (ch as u32) < 32 || 127 <= (ch as u32) <= 159
}

pub open spec fn audit_subject_rule(raw: &str, valid: bool) -> bool {
    valid == (1 <= raw.len() <= 256 && raw@.len() > 0
        && !raw@.first().is_whitespace() && !raw@.last().is_whitespace()
        && forall|i: int| 0 <= i < raw@.len() ==> !audit_control(#[trigger] raw@[i]))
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
