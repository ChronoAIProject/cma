use layer2_core::guild_shares::launch::grant_rules::*;

#[test]
fn grant_binding_and_command_scope() {
    let grant = || GrantBinding {
        owner: "a",
        workspace: "w",
        share: "s",
        agent: "x",
        version: 2,
    };
    let foreign = GrantBinding {
        agent: "y",
        ..grant()
    };
    assert!(!binding_matches(grant(), foreign, true));
    assert!(binding_matches(grant(), grant(), true));
    assert!(!binding_matches(grant(), grant(), false));
    let command = || CommandGrant {
        id: "ggr_a",
        agent: "agt_a",
        owner: "owner-a",
        mapping_version: 2,
    };
    let exact = || CommandEvidence {
        grant_id: Some("ggr_a"),
        agent: "agt_a",
        person_owner: Some("owner-a"),
        direct_api_actor: Some("owner-a"),
        policy_revision: 1,
        grant_revision: Some(2),
        replay_principal_present: false,
        api_source: true,
        continuation_present: false,
    };
    assert!(command_binding(command(), exact()));
    assert!(!command_binding(
        command(),
        CommandEvidence {
            direct_api_actor: Some("owner-b"),
            ..exact()
        }
    ));
}

#[test]
fn grant_question_state_distinguishes_exhaustion() {
    assert!(!question_state(false, Some(false)));
    assert!(question_state(false, Some(true)));
    assert!(question_state(true, None));
    assert!(!question_state(false, None));
}

#[test]
fn grant_start_refusal_priority() {
    assert_eq!(start_gate(false, true, 20, 20), StartGate::NotCovered);
    assert_eq!(start_gate(true, true, 20, 20), StartGate::Expired);
    assert_eq!(
        start_gate(true, false, 20, 20),
        StartGate::TotalLimitReached
    );
    assert_eq!(start_gate(true, false, 19, 20), StartGate::Continue);
}

#[test]
fn grant_count_and_day_rollover() {
    assert_eq!(count_start(19, 5, 20, 5), CountStart::DailyLimitReached);
    assert_eq!(
        count_start(19, 4, 20, 5),
        CountStart::Counted {
            total: 20,
            daily: 5
        }
    );
    assert_eq!(usage_today("2026-12-23", "2026-12-24", 9), 0);
    assert_eq!(usage_today("2026-12-24", "2026-12-24", 9), 9);
}

#[test]
fn grant_message_only_accepts_plain_append() {
    assert!(grant_message(true, true, false, true));
    assert!(!grant_message(true, true, true, true));
    assert!(!grant_message(false, true, false, true));
}

#[test]
fn grant_expiry_and_disable_witness() {
    assert_eq!(grant_expiry(50, None), ExpiryGate::Unreadable);
    assert_eq!(grant_expiry(50, Some(50)), ExpiryGate::NotFuture);
    assert_eq!(grant_expiry(50, Some(2592050)), ExpiryGate::Valid);
    assert_eq!(grant_expiry(50, Some(2592051)), ExpiryGate::TooFar);
    assert!(!grant_disabled(Some(100), None));
    assert!(!grant_disabled(Some(100), Some(100)));
    assert!(grant_disabled(None, Some(200)));
    assert!(grant_disabled(Some(100), Some(99)));
}
