use cma_operation_runner::receiver::provider_object_frame;

verus! {
pub open spec fn prepared_member_rule(origin_uid: &str, claim_uid: &str, origin_name: &str, claim_name: &str, origin_member: Option<&str>, assigned: &str, result: bool) -> bool {
    result == (origin_uid@ == claim_uid@ && origin_name@ == claim_name@ && origin_member.is_some() && origin_member.unwrap()@ == assigned@)
}
pub open spec fn nonexecuting_source_rule(boot_present: bool, process_absent: bool, no_conversations: bool, result: bool) -> bool {
    result == (!boot_present && process_absent && no_conversations)
}
pub open spec fn retained_rollback_matches_rule(
    observed_sandbox: &str, sandbox: &str, observed_operation: &str, operation: &str,
    observed_fence: u64, fence: u64, observed_target: ReceiverQuiescence<'_>,
    target: ReceiverQuiescence<'_>, result: bool,
) -> bool {
    result <==> (
        observed_sandbox@ == sandbox@ && observed_operation@ == operation@ && observed_fence == fence
        && match (observed_target, target) {
            (
                ReceiverQuiescence::Allocation { id: old_id, claim: old_claim, controller: old_controller },
                ReceiverQuiescence::Allocation { id, claim, controller },
            ) => (old_id@, provider_object_frame(old_claim), provider_object_frame(old_controller))
                == (id@, provider_object_frame(claim), provider_object_frame(controller)),
            _ => false,
        }
    )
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
