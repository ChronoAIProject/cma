use cma_sandbox_ops::worker::authority_rules::*;

verus! {
pub fn check_prepared_rollback_rule(facts: PreparedRollbackFacts<'_>) {
    let ghost observed = facts.observed_claim_revision;
    let ghost admitted = facts.admitted_claim_revision;
    let allowed = prepared_rollback(facts);
    assert(allowed ==> observed@ == admitted@); // checks prepared_rollback_rule with check_prepared_rollback_rule in authority_worker::prepared_rollback_rule
    let allowed = prepared_rollback(PreparedRollbackFacts {
        prepared_operation: true, admitted_sandbox: "s", parent_sandbox: "s",
        admitted_allocation: "allocation", derived_allocation: "allocation",
        observed_claim_uid: "uid", admitted_claim_uid: "uid",
        observed_claim_revision: "v1", admitted_claim_revision: "v1",
        claim_generation: 7, admitted_generation: 7, binding_generation: Some(7), boot_bound: true,
    });
    assert(allowed);
    let refused = prepared_rollback(PreparedRollbackFacts {
        prepared_operation: true, admitted_sandbox: "s", parent_sandbox: "s",
        admitted_allocation: "allocation", derived_allocation: "allocation",
        observed_claim_uid: "uid", admitted_claim_uid: "uid",
        observed_claim_revision: "v2", admitted_claim_revision: "v1",
        claim_generation: 7, admitted_generation: 7, binding_generation: Some(7), boot_bound: true,
    });
    assert(!refused);
}
pub fn check_prepared_member_rule(origin_member: Option<&str>, assigned: &str) {
    let result = prepared_member("uid", "uid", "claim", "claim", origin_member, assigned);
    assert(result ==> origin_member.is_some() && origin_member.unwrap()@ == assigned@);
    let result = prepared_member("uid", "uid", "claim", "claim", Some("member"), "member");
    assert(result);
    let result = prepared_member("uid", "uid", "claim", "claim", Some("foreign"), "member");
    assert(!result); // checks prepared_member_rule with check_prepared_member_rule in authority_worker::prepared_member_rule
}
pub fn check_nonexecuting_source_rule(boot: bool, absent: bool, no_conversations: bool) {
    let result = nonexecuting_source(boot, absent, no_conversations);
    assert(result ==> !boot && absent && no_conversations);
    let result = nonexecuting_source(false, true, true);
    assert(result);
    let result = nonexecuting_source(false, false, true);
    assert(!result); // checks nonexecuting_source_rule with check_nonexecuting_source_rule in authority_worker::nonexecuting_source_rule
}
pub fn check_retained_rollback_matches_rule(observed: u64, current: u64, target_matches: bool) {
    let result = retained_rollback_matches("s", "s", "op", "op", observed, current, target_matches, true);
    assert(result ==> observed == current && target_matches);
    let result = retained_rollback_matches("s", "s", "op", "op", 7, 7, true, true);
    assert(result);
    let result = retained_rollback_matches("s", "s", "op", "op", 7, 8, true, true);
    assert(!result); // checks retained_rollback_matches_rule with check_retained_rollback_matches_rule in authority_worker::retained_rollback_matches_rule
}
pub fn check_restore_pin_rule(operation: &str, recorded: &str) {
    let result = restore_pin(Some((recorded, true)), operation);
    assert(result ==> recorded@ == operation@);
    let result = restore_pin(Some(("old", false)), "current");
    assert(result);
    let result = restore_pin(Some(("old", true)), "current");
    assert(!result); // checks restore_pin_rule with check_restore_pin_rule in authority_worker::restore_pin_rule
}
pub fn check_receiver_matches_rule(recorded: ReceiverCoordinates<'_>, observed: ReceiverCoordinates<'_>) {
    let ghost old_boot = recorded.boot;
    let ghost boot = observed.boot;
    let result = receiver_matches(Some(recorded), observed);
    assert(result ==> old_boot@ == boot@);
    let result = receiver_matches(
        Some(ReceiverCoordinates { sandbox: "s", generation: 7, home: "h", boot: "a" }),
        ReceiverCoordinates { sandbox: "s", generation: 7, home: "h", boot: "a" },
    );
    assert(result);
    let result = receiver_matches(
        Some(ReceiverCoordinates { sandbox: "s", generation: 7, home: "h", boot: "b" }),
        ReceiverCoordinates { sandbox: "s", generation: 7, home: "h", boot: "a" },
    );
    assert(!result); // checks receiver_matches_rule with check_receiver_matches_rule in authority_worker::receiver_matches_rule
}
}
