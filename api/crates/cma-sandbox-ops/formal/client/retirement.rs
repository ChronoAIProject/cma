use cma_sandbox_ops::retirement_rules::*;

verus! {
pub fn check_retired_purge_time_rule(timestamp: String, publication: RetirementPublication) {
    let ghost original_time = timestamp;
    let retired = retired_purge_time(RetirementPublication::Retired { purge_after: timestamp });
    let pending = retired_purge_time(RetirementPublication::Pending);
    let stale = retired_purge_time(RetirementPublication::StaleFence);
    let superseded = retired_purge_time(RetirementPublication::Superseded);
    assert(retired == Some(original_time) && pending is None && stale is None && superseded is None); // checks retired_purge_time_rule with check_retired_purge_time_rule in retirement::retired_purge_time_keeps_the_original_receipt
    let ghost observed = publication;
    let result = retired_purge_time(publication);
    assert(result is Some <==> observed is Retired);
}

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
