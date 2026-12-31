verus! {
pub open spec fn qualified_direct_sandbox_rule(valid: bool, observed: &str, expected: &str, accepted: bool) -> bool {
    accepted <==> (valid && observed@ == expected@)
}

pub open spec fn direct_update_paused_rule(status: SandboxStatus, paused: bool) -> bool {
    paused <==> status is Paused
}

pub open spec fn direct_binding_hold_rule(held: bool, allowed: bool, defer: bool) -> bool {
    defer <==> (held && !allowed)
}

pub open spec fn direct_pause_in_flight_rule(operation: Option<MajorOpKind>, defer: bool) -> bool {
    defer <==> operation == Some(MajorOpKind::PauseSandbox)
}

pub open spec fn direct_bucket_assigned_rule(assigned: &[u16], bucket: u16, owned: bool) -> bool {
    owned <==> (exists|index: int| 0 <= index < assigned@.len() && #[trigger] assigned@[index] == bucket)
}

pub open spec fn direct_read_failure_rule(failure: DirectStoreFailure, result: (&str, bool)) -> bool {
    &&& result.1 <==> !(failure is Unavailable)
    &&& result.0@ == if result.1 { "store_error"@ } else { "store_unavailable"@ }
}

pub open spec fn direct_recovery_failure_rule(failure: Option<DirectStoreFailure>, reason: &str) -> bool {
    reason@ == if failure == Some(DirectStoreFailure::Conflict) {
        "lost_revive_conflict"@
    } else {
        "lost_revive_unavailable"@
    }
}

pub open spec fn direct_schedule_failure_rule(failure: DirectStoreFailure, result: DirectScheduleFailure) -> bool {
    &&& (result is RecheckOwnership) <==> failure is Conflict
    &&& (result is Finished) <==> failure is Missing
    &&& (result is DeferUnavailable) <==> failure is Unavailable
    &&& (result is Refused) <==> failure is Other
}
}
