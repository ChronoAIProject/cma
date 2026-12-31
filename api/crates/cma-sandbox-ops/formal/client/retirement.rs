use cma_sandbox_ops::retirement_rules::*;

verus! {
pub fn check_retirement_identity_field_rule(bytes: usize, trimmed: bool, control: bool) {
    let valid = retirement_identity_field(bytes, trimmed, control);
    assert(valid ==> (1 <= bytes <= 512 && trimmed && !control));
    let valid = retirement_identity_field(512, true, false);
    assert(valid);
    let too_long = retirement_identity_field(513, true, false);
    assert(!too_long); // checks retirement_identity_field_rule with check_retirement_identity_field_rule in retirement::retirement_identity_field_rule
}
pub fn check_retirement_request_allowed_rule(now: i64, sandbox: bool, owner: bool, operation: bool, member: bool) {
    let allowed = retirement_request_allowed(now, sandbox, owner, operation, member);
    assert(allowed ==> now >= 0 && sandbox && owner && operation && member);
    let allowed = retirement_request_allowed(0, true, true, true, true);
    assert(allowed);
    let missing_member = retirement_request_allowed(0, true, true, true, false);
    assert(!missing_member); // checks retirement_request_allowed_rule with check_retirement_request_allowed_rule in retirement::retirement_request_allowed_rule
}
pub fn check_terminal_work_fence_rule(retained: u64, held: u64) {
    let result = terminal_work_fence(retained, held);
    assert(result.is_some() ==> result.unwrap() > held && result.unwrap() > retained);
    let accepted = terminal_work_fence(9, 11);
    assert(accepted == Some(12)); // checks terminal_work_fence_rule with check_terminal_work_fence_rule in retirement::terminal_work_fence_rule
    let refused = terminal_work_fence(9, u64::MAX);
    assert(refused.is_none());
}
}
