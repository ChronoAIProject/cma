use cma_sandbox_ops::agent_worker::retained_connection_rules::*;

verus! {

pub fn check_recovery_candidate_rule(in_scope: bool, observed: &str, routed: &str, eligible: bool) {
    let allowed = retained_recovery_candidate_allowed(in_scope, observed, routed, eligible);
    assert(allowed ==> in_scope && eligible && observed@ == routed@); // checks recovery_candidate_rule with check_recovery_candidate_rule in retained_connection::retained_recovery_rejects_a_foreign_or_ineligible_candidate
    let exact = retained_recovery_candidate_allowed(true, "sandbox", "sandbox", true);
    assert(exact);
    let misplaced = retained_recovery_candidate_allowed(true, "other", "sandbox", true);
    assert(!misplaced);
}

pub fn check_recovery_receiver_rule(
    placement: Option<RecoveryPlacement<'_>>,
    sandbox: &str,
    received: RecoveryReceiver<'_>,
    expected: RecoveryReceiver<'_>,
) {
    let ghost exact_placement = placement.is_some()
        && placement.unwrap().agent@ == expected.agent@
        && placement.unwrap().sandbox@ == sandbox@;
    let ghost exact_receiver = received.agent@ == expected.agent@
        && received.member@ == expected.member@
        && received.protocol == expected.protocol;
    let matched = retained_recovery_receiver_matches(placement, sandbox, received, expected);
    assert(matched <==> exact_placement && exact_receiver); // checks recovery_receiver_rule with check_recovery_receiver_rule in retained_connection::receiver_requires_the_routed_placement_and_member
    let exact = retained_recovery_receiver_matches(
        Some(RecoveryPlacement { agent: "agent", sandbox: "sandbox" }), "sandbox",
        RecoveryReceiver { agent: "agent", member: "worker", protocol: 2 },
        RecoveryReceiver { agent: "agent", member: "worker", protocol: 2 },
    );
    assert(exact);
    let missing = retained_recovery_receiver_matches(
        None, "sandbox",
        RecoveryReceiver { agent: "agent", member: "worker", protocol: 2 },
        RecoveryReceiver { agent: "agent", member: "worker", protocol: 2 },
    );
    assert(!missing);
    let foreign = retained_recovery_receiver_matches(
        Some(RecoveryPlacement { agent: "agent", sandbox: "sandbox" }), "sandbox",
        RecoveryReceiver { agent: "agent", member: "other", protocol: 2 },
        RecoveryReceiver { agent: "agent", member: "worker", protocol: 2 },
    );
    assert(!foreign);
}

pub fn check_retained_park_retirement_rule(consumed: bool, current: bool) {
    let action = retained_park_retirement_plan(consumed, current);
    assert(action == RetainedParkRetirement::Confirm ==> current && consumed); // checks retained_park_retirement_rule with check_retained_park_retirement_rule in retained_connection::only_a_current_owner_can_confirm_a_consumed_park
    let confirmed = retained_park_retirement_plan(true, true);
    assert(confirmed == RetainedParkRetirement::Confirm);
    let revoked = retained_park_retirement_plan(true, false);
    assert(revoked == RetainedParkRetirement::KeepPending);
    let unconsumed = retained_park_retirement_plan(false, false);
    assert(unconsumed == RetainedParkRetirement::Continue);
}

pub fn check_retained_park_wait_rule(attached: bool, pending: bool) {
    let blocks = retained_park_still_blocks(attached, pending);
    assert(!blocks ==> attached && pending); // checks retained_park_wait_rule with check_retained_park_wait_rule in retained_connection::parked_target_requires_its_own_pending_retirement
    let already_attached = retained_park_still_blocks(true, true);
    assert(!already_attached);
    let alone = retained_park_still_blocks(true, false);
    assert(alone);
}

}
