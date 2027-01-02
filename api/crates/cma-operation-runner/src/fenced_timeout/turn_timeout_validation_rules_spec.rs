verus! {

pub open spec fn timeout_control_scalar(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn timeout_identifier_shape(value: &str, limit: usize) -> bool {
    &&& 0 < value.spec_bytes().len() <= limit
    &&& forall |i: int| 0 <= i < value@.len() ==> !timeout_control_scalar(#[trigger] value@[i])
}

pub open spec fn timeout_identifier_rule(value: &str, limit: usize, valid: bool) -> bool {
    valid == timeout_identifier_shape(value, limit)
}

pub open spec fn timeout_hex_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> (48 <= #[trigger] bytes[i] <= 57
        || 65 <= bytes[i] <= 70 || 97 <= bytes[i] <= 102)
}

pub open spec fn timeout_hex_shape(value: &str, width: usize) -> bool {
    let bytes = value.spec_bytes();
    bytes.len() == width && timeout_hex_prefix(bytes, bytes.len() as int)
}

pub open spec fn timeout_hex_rule(value: &str, width: usize, valid: bool) -> bool {
    valid == timeout_hex_shape(value, width)
}

pub open spec fn retained_turn_binding_rule(binding: &RetainedTurnBinding<'_>, prompt: &str, valid: bool) -> bool {
    valid == (timeout_identifier_shape(binding.agent, 256)
        && timeout_identifier_shape(binding.command, 256)
        && timeout_identifier_shape(binding.creation_key, 256)
        && timeout_hex_shape(binding.creation_fingerprint, 64)
        && timeout_hex_shape(binding.boot, 32)
        && timeout_identifier_shape(binding.conversation, 1024)
        && binding.generation > 0 && binding.turn > 0 && binding.operation > 0
        && binding.prompt@ == prompt@)
}

pub open spec fn turn_incarnation_rule(retained: (&str, &str, &str), current: (&str, &str, &str), same: bool) -> bool {
    same == (retained.0@ == current.0@ && retained.1@ == current.1@ && retained.2@ == current.2@)
}

pub open spec fn retained_timeout_armed_rule(disposition: RetainedTimeoutDisposition, armed: bool) -> bool {
    armed == (disposition is Armed)
}

pub open spec fn retained_approval_window_check_rule(
    cause: RetainedTimeoutCause, budget_present: bool, check: ApprovalWindowCheck,
) -> bool {
    &&& (check is Invalid) == (budget_present && cause is ServiceDeadline)
    &&& (check is Read) == (budget_present && cause is ApprovalBudget)
    &&& (check is Skip) == (!budget_present || !(cause is ServiceDeadline || cause is ApprovalBudget))
}

pub open spec fn retained_approval_window_matches_rule(
    retained: (i64, i64), actual: (Option<i64>, Option<i64>), open: bool, armed: bool, valid: bool,
) -> bool {
    let start_agrees = actual.0 is None || actual.0 == Some(retained.0);
    let end_agrees = actual.1 is None || actual.1 == Some(retained.1);
    valid == (start_agrees && end_agrees && (open ==> armed == (actual.1 is Some)))
}

pub open spec fn retained_timeout_envelope_rule(facts: &RetainedTimeoutEnvelope, valid: bool) -> bool {
    let terminal_agrees = !(facts.disposition matches RetainedTimeoutDisposition::Terminal { committed_at_ms }
        && (committed_at_ms < facts.deadline_at_ms || committed_at_ms != facts.observed_at_ms));
    valid == (facts.version == 1 && facts.uuid_valid
        && 0 < facts.revision <= 9_007_199_254_740_991
        && 0 <= facts.waiting_since_ms <= facts.deadline_at_ms
        && facts.waiting_since_ms <= facts.observed_at_ms
        && (facts.cause is ServiceDeadline && !(facts.disposition is Dormant) || facts.budget_present)
        && terminal_agrees)
}

}
