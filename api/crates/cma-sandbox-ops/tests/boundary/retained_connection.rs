use cma_sandbox_ops::agent_worker::retained_connection_rules::{
    retained_park_retirement_plan, retained_park_still_blocks, retained_recovery_candidate_allowed,
    retained_recovery_receiver_matches, RecoveryPlacement, RecoveryReceiver,
    RetainedParkRetirement,
};

#[test]
fn retained_recovery_rejects_a_foreign_or_ineligible_candidate() {
    assert!(retained_recovery_candidate_allowed(
        true, "sandbox", "sandbox", true
    ));
    assert!(!retained_recovery_candidate_allowed(
        false, "sandbox", "sandbox", true
    ));
    assert!(!retained_recovery_candidate_allowed(
        true, "foreign", "sandbox", true
    ));
    assert!(!retained_recovery_candidate_allowed(
        true, "sandbox", "sandbox", false
    ));
}

#[test]
fn receiver_requires_the_routed_placement_and_member() {
    let matches = |placement, agent, member, protocol| {
        retained_recovery_receiver_matches(
            placement,
            "sandbox",
            RecoveryReceiver {
                agent,
                member,
                protocol,
            },
            RecoveryReceiver {
                agent: "agent",
                member: "worker",
                protocol: 2,
            },
        )
    };
    let placement = || {
        Some(RecoveryPlacement {
            agent: "agent",
            sandbox: "sandbox",
        })
    };

    assert!(matches(placement(), "agent", "worker", 2));
    assert!(!matches(None, "agent", "worker", 2));
    assert!(!matches(placement(), "other", "worker", 2));
    assert!(!matches(placement(), "agent", "other", 2));
    assert!(!matches(placement(), "agent", "worker", 3));
    assert!(!matches(
        Some(RecoveryPlacement {
            agent: "agent",
            sandbox: "other"
        }),
        "agent",
        "worker",
        2,
    ));
    assert!(!matches(
        Some(RecoveryPlacement {
            agent: "other",
            sandbox: "sandbox"
        }),
        "agent",
        "worker",
        2,
    ));
}

#[test]
fn only_a_current_owner_can_confirm_a_consumed_park() {
    use RetainedParkRetirement::{Confirm, Continue, KeepPending};

    assert_eq!(retained_park_retirement_plan(true, true), Confirm);
    assert_eq!(retained_park_retirement_plan(true, false), KeepPending);
    assert_eq!(retained_park_retirement_plan(false, true), Continue);
    assert_eq!(retained_park_retirement_plan(false, false), Continue);
}

#[test]
fn parked_target_requires_its_own_pending_retirement() {
    assert!(!retained_park_still_blocks(true, true));
    assert!(retained_park_still_blocks(false, true));
    assert!(retained_park_still_blocks(true, false));
    assert!(retained_park_still_blocks(false, false));
}
