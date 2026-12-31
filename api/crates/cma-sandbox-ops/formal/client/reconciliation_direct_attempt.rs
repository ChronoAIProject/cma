use cma_sandbox_domain::{lease::MajorOpKind as DirectUpdateOp, status::SandboxStatus as DirectUpdateStatus};
use cma_sandbox_ops::reconciliation_direct_attempt_rules::*;

verus! {
pub fn check_qualified_direct_sandbox_rule(valid: bool, observed: &str, expected: &str) {
    let result = qualified_direct_sandbox(valid, observed, expected);
    assert(result <==> (valid && observed@ == expected@)); // checks qualified_direct_sandbox_rule with check_qualified_direct_sandbox_rule in reconciliation_direct_attempt::identity_and_lifecycle_are_exact
}
pub fn check_direct_update_paused_rule(status: DirectUpdateStatus) {
    let result = direct_update_paused(status);
    assert(result <==> status == DirectUpdateStatus::Paused); // checks direct_update_paused_rule with check_direct_update_paused_rule in reconciliation_direct_attempt::identity_and_lifecycle_are_exact
}
pub fn check_direct_binding_hold_rule(held: bool, allowed: bool) {
    let defer = direct_binding_hold(held, allowed);
    assert(defer <==> (held && !allowed)); // checks direct_binding_hold_rule with check_direct_binding_hold_rule in reconciliation_direct_attempt::identity_and_lifecycle_are_exact
}
pub fn check_direct_pause_in_flight_rule(operation: Option<DirectUpdateOp>) {
    let defer = direct_pause_in_flight(operation);
    assert(defer <==> operation == Some(DirectUpdateOp::PauseSandbox)); // checks direct_pause_in_flight_rule with check_direct_pause_in_flight_rule in reconciliation_direct_attempt::identity_and_lifecycle_are_exact
}
pub fn check_direct_bucket_assigned_rule(assigned: &[u16], bucket: u16) {
    let owned = direct_bucket_assigned(assigned, bucket);
    assert(owned <==> (exists|index: int| 0 <= index < assigned@.len() && #[trigger] assigned@[index] == bucket)); // checks direct_bucket_assigned_rule with check_direct_bucket_assigned_rule in reconciliation_direct_attempt::placement_must_contain_the_queued_bucket
}
pub fn check_direct_read_failure_rule(failure: DirectStoreFailure) {
    let (reason, log) = direct_read_failure(failure);
    assert(if failure is Unavailable { reason@ == "store_unavailable"@ && !log } else { reason@ == "store_error"@ && log }); // checks direct_read_failure_rule with check_direct_read_failure_rule in reconciliation_direct_attempt::direct_store_routes_keep_the_stage_specific_result
}
pub fn check_direct_recovery_failure_rule(failure: Option<DirectStoreFailure>) {
    let reason = direct_recovery_failure(failure);
    assert(if failure == Some(DirectStoreFailure::Conflict) { reason@ == "lost_revive_conflict"@ } else { reason@ == "lost_revive_unavailable"@ }); // checks direct_recovery_failure_rule with check_direct_recovery_failure_rule in reconciliation_direct_attempt::direct_store_routes_keep_the_stage_specific_result
}
pub fn check_direct_schedule_failure_rule(failure: DirectStoreFailure) {
    let result = direct_schedule_failure(failure);
    let ghost exact = match failure {
        DirectStoreFailure::Conflict => result is RecheckOwnership,
        DirectStoreFailure::Missing => result is Finished,
        DirectStoreFailure::Unavailable => result is DeferUnavailable,
        DirectStoreFailure::Other => result is Refused,
    };
    assert(exact); // checks direct_schedule_failure_rule with check_direct_schedule_failure_rule in reconciliation_direct_attempt::direct_store_routes_keep_the_stage_specific_result
}
}
