use cma_sandbox_ops::worker::failure_rules::*;

verus! {
pub fn check_initial_retry_is_transient_rule(retryable: bool) {
    let result = initial_retry_is_transient(retryable);
    assert(result is Transient ==> retryable);
    let accepted = initial_retry_is_transient(true);
    assert(accepted is Transient);
    let refused = initial_retry_is_transient(false);
    assert(refused is ExternalAction); // checks initial_retry_is_transient_rule with check_initial_retry_is_transient_rule in failure_worker::failure_class_rule
}
pub fn check_stale_fence_rule(class: &str) {
    let result = stale_fence(class);
    assert(result ==> class@ == "stale_fence"@);
    let found = stale_fence("stale_fence");
    assert(found);
    let other = stale_fence("retryable_transient");
    assert(!other); // checks stale_fence_rule with check_stale_fence_rule in failure_worker::stale_fence_rule
}
pub fn check_use_generic_detail_rule(filtered: &str) {
    let result = use_generic_detail(filtered, false);
    assert(result@ == filtered@);
    let result = use_generic_detail("fixture", false);
    assert(result@ == "fixture"@);
    let generic = use_generic_detail("", true);
    assert(generic@ == "lifecycle operation failed"@); // checks use_generic_detail_rule with check_use_generic_detail_rule in failure_worker::use_generic_detail_rule
}
pub fn check_adapter_claim_rule(unschedulable: bool, pending: bool) {
    let result = adapter_claim(unschedulable, pending);
    assert(result.1 == pending);
    let unscheduled = adapter_claim(true, false);
    assert(unscheduled.0@ == "runtime pod could not be scheduled; original identity retained"@ && !unscheduled.1);
    let ready = adapter_claim(false, true);
    assert(ready.0@ == "native claim is not ready; original identity retained"@ && ready.1); // checks adapter_claim_rule with check_adapter_claim_rule in failure_worker::adapter_claim_rule
}
pub fn check_startup_detail_rule(kind: StartupFailureKind) {
    let result = startup_detail(kind);
    assert(result@ == "runtime startup is held after repeated startup failures (out_of_memory)"@ ==> kind is OutOfMemory);
    let result = startup_detail(StartupFailureKind::OutOfMemory);
    assert(result@ == "runtime startup is held after repeated startup failures (out_of_memory)"@); // checks startup_detail_rule with check_startup_detail_rule in failure_worker::startup_detail_rule
    let other = startup_detail(StartupFailureKind::Terminated);
    assert(other@ == "runtime startup is held after repeated startup failures (terminated)"@);
}
pub fn check_startup_hold_delay_rule(attempts: u32) {
    let delay = startup_hold_delay(attempts);
    assert(30 <= delay <= 300);
    let first = startup_hold_delay(0);
    assert(first == 30);
    let capped = startup_hold_delay(5);
    assert(capped == 300); // checks startup_hold_delay_rule with check_startup_hold_delay_rule in failure_worker::startup_hold_delay_rule
}
pub fn check_first_command_token_rule(tokens: &[&str]) {
    let result = first_command_token(tokens);
    assert(result.is_some() ==> 0 < result.unwrap() < tokens@.len());
    let first = first_command_token(&["command", "7", "command", "8"]);
    assert(first == Some(1)); // checks first_command_token_rule with check_first_command_token_rule in failure_worker::install_failure_rule
    let refused = first_command_token(&["command"]);
    assert(refused.is_none());
}
}
