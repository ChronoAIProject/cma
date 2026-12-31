use cma_sandbox_ops::agent_worker::capacity_rules::*;

verus! {

pub fn check_capacity_identity_rule(current: CapacityIdentity<'_>, retained: CapacityIdentity<'_>) {
    let ghost current_turn = current.active_turn;
    let ghost retained_turn = retained.active_turn;
    let matches = matches_capacity_identity(current, retained);
    assert(matches ==> current_turn == retained_turn); // checks capacity_identity_rule with check_capacity_identity_rule in capacity_recovery::retained_request_refuses_displaced_agent_and_fence
    let exact = matches_capacity_identity(
        CapacityIdentity { agent: "agent", creation_key: "key", creation_fingerprint: "hash", conversation: Some("conversation"), generation: Some(3), active_turn: Some(4) },
        CapacityIdentity { agent: "agent", creation_key: "key", creation_fingerprint: "hash", conversation: Some("conversation"), generation: Some(3), active_turn: Some(4) },
    );
    assert(exact);
    let idle = matches_capacity_identity(
        CapacityIdentity { agent: "agent", creation_key: "key", creation_fingerprint: "hash", conversation: Some("conversation"), generation: Some(3), active_turn: None },
        CapacityIdentity { agent: "agent", creation_key: "key", creation_fingerprint: "hash", conversation: Some("conversation"), generation: Some(3), active_turn: Some(4) },
    );
    assert(!idle);
}

pub fn check_capacity_fence_rule(writer: u64, agent: u64, work: u64) {
    let matches = matches_capacity_fence(writer, agent, work);
    assert(matches ==> writer as int + 1 == agent as int && work <= agent); // checks capacity_fence_rule with check_capacity_fence_rule in capacity_recovery::retained_request_refuses_displaced_agent_and_fence
    let exact = matches_capacity_fence(6, 7, 7);
    assert(exact);
    let stale = matches_capacity_fence(5, 7, 7);
    assert(!stale);
    let overflow = matches_capacity_fence(u64::MAX, 0, 0);
    assert(!overflow);
}

pub fn check_capacity_boot_rule(boot: Option<&str>, generation: Option<u64>) {
    let identity = capacity_boot(boot, generation);
    assert(identity.is_some() ==> generation == Some(identity.unwrap().1)); // checks capacity_boot_rule with check_capacity_boot_rule in capacity_recovery::retained_request_refuses_displaced_agent_and_fence
    let exact = capacity_boot(Some("boot"), Some(7));
    assert(exact.is_some() && exact.unwrap().0@ == "boot"@ && exact.unwrap().1 == 7);
    let missing = capacity_boot(None, Some(7));
    assert(missing.is_none());
}

pub fn check_capacity_completion_rule(attaching: bool, revision: u64) {
    let plan = recovery_completion(attaching, revision);
    assert(match plan { RecoveryCompletion::Finish { revision: successor } => attaching && successor as int == revision as int + 1, _ => true }); // checks capacity_completion_rule with check_capacity_completion_rule in capacity_recovery::completion_requires_the_exact_transition_before_activation
    let next = recovery_completion(true, 8);
    assert(next == RecoveryCompletion::Finish { revision: 9 });
    let overflow = recovery_completion(true, u64::MAX);
    assert(overflow == RecoveryCompletion::Overflow);
    let retained = recovery_completion(false, 8);
    assert(retained == RecoveryCompletion::Retained);
}

}
