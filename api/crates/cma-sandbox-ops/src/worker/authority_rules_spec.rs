verus! {
pub open spec fn prepared_rollback_rule(f: PreparedRollbackFacts, result: bool) -> bool {
    result == (f.prepared_operation && f.admitted_sandbox@ == f.parent_sandbox@ && f.admitted_allocation@ == f.derived_allocation@
        && f.observed_claim_uid@ == f.admitted_claim_uid@ && f.observed_claim_revision@ == f.admitted_claim_revision@
        && f.claim_generation == f.admitted_generation && f.binding_generation == Some(f.admitted_generation) && f.boot_bound)
}
pub open spec fn prepared_member_rule(origin_uid: &str, claim_uid: &str, origin_name: &str, claim_name: &str, origin_member: Option<&str>, assigned: &str, result: bool) -> bool {
    result == (origin_uid@ == claim_uid@ && origin_name@ == claim_name@ && origin_member.is_some() && origin_member.unwrap()@ == assigned@)
}
pub open spec fn nonexecuting_source_rule(boot_present: bool, process_absent: bool, no_conversations: bool, result: bool) -> bool {
    result == (!boot_present && process_absent && no_conversations)
}
pub open spec fn retained_rollback_matches_rule(observed_sandbox: &str, sandbox: &str, observed_operation: &str, operation: &str, observed_fence: u64, fence: u64, target_matches: bool, allocation: bool, result: bool) -> bool {
    result == (observed_sandbox@ == sandbox@ && observed_operation@ == operation@ && observed_fence == fence && target_matches && allocation)
}
pub open spec fn restore_pin_rule(restore: Option<(&str,bool)>, operation: &str, result: bool) -> bool {
    result == (restore.is_some() && (!restore.unwrap().1 || restore.unwrap().0@ == operation@))
}
pub open spec fn receiver_matches_rule(recorded: Option<ReceiverCoordinates>, observed: ReceiverCoordinates, result: bool) -> bool {
    result == (recorded.is_some() && recorded.unwrap().sandbox@ == observed.sandbox@
        && recorded.unwrap().generation == observed.generation && recorded.unwrap().home@ == observed.home@
        && recorded.unwrap().boot@ == observed.boot@)
}
pub open spec fn claim_matches_rule(observed_sandbox: &str, sandbox: &str, observed_owner: &str, owner: &str, result: bool) -> bool {
    result == (observed_sandbox@ == sandbox@ && observed_owner@ == owner@)
}
pub open spec fn rollback_requested_rule(expected: Option<&str>, operation: &str, fencing: bool, result: bool) -> bool {
    result == (expected.is_none() || (expected.unwrap()@ == operation@ && fencing))
}
pub open spec fn lifecycle_roster_fits_rule(count: usize, limit: usize, result: bool) -> bool {
    !result == (count > limit)
}
}
