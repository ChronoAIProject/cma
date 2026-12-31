use cma_sandbox_adapter::hosted_acp_declaration::{
    ready_identity_matches, ready_output_missing, ready_owner_protocol_matches, ready_owners_match,
    ready_ownership_refusal, ready_uses_legacy_json_budget, ReadyOwner, ReadyOwnershipRefusal,
};

#[test]
fn ready_json_budget_selects_only_unadmitted_bounded_output() {
    for (bounded, pools, uses_legacy) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
        (false, true, false),
    ] {
        assert_eq!(ready_uses_legacy_json_budget(bounded, pools), uses_legacy);
    }
    for (bounded, present, refused) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
        (false, true, false),
    ] {
        assert_eq!(ready_output_missing(bounded, present), refused);
    }
}

#[test]
fn ready_declaration_requires_both_exact_lanes() {
    for (lanes, expected) in [
        (vec!["ctl", "conv"], true),
        (vec!["conv", "other", "ctl", "ctl"], true),
        (vec!["ctl"], false),
        (vec!["conv"], false),
        (vec!["CTL", "conv"], false),
        (vec!["ctl", "conv "], false),
        (vec![], false),
    ] {
        let lanes: Vec<_> = lanes.into_iter().map(str::to_owned).collect();
        assert_eq!(
            ready_identity_matches("ready", 1, "agent-1", "agent-1", &lanes),
            expected
        );
    }
}

#[test]
fn ready_declaration_requires_exact_kind_version_and_agent() {
    let lanes = ["ctl".to_owned(), "conv".to_owned()];
    for (kind, version, agent, expected) in [
        ("ready", 1, "agent-1", true),
        ("Ready", 1, "agent-1", false),
        ("ready", 0, "agent-1", false),
        ("ready", 2, "agent-1", false),
        ("ready", 1, "agent-10", false),
    ] {
        assert_eq!(
            ready_identity_matches(kind, version, agent, "agent-1", &lanes),
            expected
        );
    }
}

#[test]
fn ready_ownership_checks_the_protocol_and_every_owner_field() {
    assert!(ready_owner_protocol_matches(1, 1));
    assert!(!ready_owner_protocol_matches(2, 1));
    for (protocol, agent_id, instance_id, epoch, expected) in [
        (1, "agent-1", "manager-1", 2, true),
        (2, "agent-1", "manager-1", 2, false),
        (1, "agent-2", "manager-1", 2, false),
        (1, "agent-1", "manager-2", 2, false),
        (1, "agent-1", "manager-1", 3, false),
    ] {
        assert_eq!(
            ready_owners_match(
                ReadyOwner {
                    protocol,
                    agent_id,
                    instance_id,
                    epoch
                },
                ReadyOwner {
                    protocol: 1,
                    agent_id: "agent-1",
                    instance_id: "manager-1",
                    epoch: 2
                },
            ),
            expected
        );
    }
}

#[test]
fn ready_ownership_preserves_both_distinct_refusals() {
    assert!(ready_ownership_refusal(true, true, true, true).is_none());
    assert!(ready_ownership_refusal(false, false, false, false).is_none());
    assert!(matches!(
        ready_ownership_refusal(false, true, false, true),
        Some(ReadyOwnershipRefusal::Unowned)
    ));
    for (declared, exact, output_present) in [
        (false, false, true),
        (true, false, true),
        (true, true, false),
    ] {
        assert!(matches!(
            ready_ownership_refusal(true, declared, exact, output_present),
            Some(ReadyOwnershipRefusal::MissingCapabilities)
        ));
    }
}
