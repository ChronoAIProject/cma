verus! {
pub open spec fn initial_retry_is_transient_rule(retryable: bool, result: InitialRetry) -> bool {
    if retryable { result is Transient } else { result is ExternalAction }
}
pub open spec fn stale_fence_rule(class: &str, result: bool) -> bool {
    result == (class@ == "stale_fence"@)
}
pub open spec fn diagnostic_whitespace(c: char) -> bool {
    let n = c as u32;
    (9 <= n <= 13) || n == 32 || n == 133 || n == 160 || n == 5760
        || (8192 <= n <= 8202) || n == 8232 || n == 8233 || n == 8239 || n == 8287 || n == 12288
}
pub open spec fn use_generic_detail_rule(filtered: &[char], result: bool) -> bool {
    result == (forall|i: int| 0 <= i < filtered@.len() ==> diagnostic_whitespace(#[trigger] filtered@[i]))
}
pub open spec fn adapter_claim_rule(unschedulable: bool, pending: bool, result: (&str,bool)) -> bool {
    result.1 == pending
        && (if unschedulable { result.0@ == "runtime pod could not be scheduled; original identity retained"@ }
            else { result.0@ == "native claim is not ready; original identity retained"@ })
}
pub open spec fn startup_detail_rule(kind: StartupFailureKind, result: &str) -> bool {
    (kind is ExitedBeforeServing && result@ == "runtime startup is held after repeated startup failures (exited_before_serving)"@)
        || (kind is OutOfMemory && result@ == "runtime startup is held after repeated startup failures (out_of_memory)"@)
        || (kind is Terminated && result@ == "runtime startup is held after repeated startup failures (terminated)"@)
}
pub open spec fn startup_hold_delay_rule(attempts: u32, result: u64) -> bool {
    (attempts == 0 && result == 30) || (attempts == 1 && result == 60)
        || (attempts == 2 && result == 120) || (attempts == 3 && result == 240)
        || (attempts >= 4 && result == 300)
}
pub open spec fn first_command_token_rule(tokens: &[&str], result: Option<usize>) -> bool {
    match result {
        None => forall |i: int| 0 <= i && i + 1 < tokens@.len() ==> tokens@[i]@ != "command"@,
        Some(index) => 1 <= index < tokens@.len() && tokens@[index as int - 1]@ == "command"@
            && forall |i: int| 0 <= i < index as int - 1 ==> tokens@[i]@ != "command"@,
    }
}
}
