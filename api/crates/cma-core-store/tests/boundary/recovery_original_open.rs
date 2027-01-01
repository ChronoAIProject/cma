use cma_core_store::agent_capacity_recovery::original_open::{
    recovery_numbered_open_required, recovery_open_retained, recovery_original_open_matches,
    RetainedOpenFields,
};

#[test]
fn only_the_conventional_key_reuses_the_retained_open_alone() {
    let conventional = "agent:a:open:v1";
    assert!(!recovery_numbered_open_required(conventional, conventional));
    assert!(recovery_numbered_open_required(
        "agent:a:startup:7:open",
        conventional
    ));
    assert!(recovery_numbered_open_required(
        "agent:other:open:v1",
        conventional
    ));
}

#[test]
fn numbered_open_binds_the_original_conversation_and_receipt() {
    let retained = RetainedOpenFields {
        effect_key: "agent:a:startup:7:open",
        request_digest: "digest",
        completed_at: "2026-11-11T00:00:00Z",
    };
    assert!(recovery_original_open_matches(
        retained,
        retained,
        Some("original"),
        "original"
    ));
    assert!(!recovery_original_open_matches(
        retained,
        retained,
        Some("foreign"),
        "original"
    ));
    assert!(!recovery_original_open_matches(
        retained, retained, None, "original"
    ));
    for changed in [
        RetainedOpenFields {
            effect_key: "agent:a:startup:8:open",
            ..retained
        },
        RetainedOpenFields {
            request_digest: "foreign-digest",
            ..retained
        },
        RetainedOpenFields {
            completed_at: "2026-11-11T00:00:01Z",
            ..retained
        },
    ] {
        assert!(!recovery_original_open_matches(
            changed,
            retained,
            Some("original"),
            "original"
        ));
    }
}

#[test]
fn an_open_is_retained_for_one_agent_and_one_receipt() {
    use cma_core_store::agent_capacity_recovery::result_rules::RecoveryIdentity;

    let agent = RecoveryIdentity {
        agent: "a",
        key: "k",
        fingerprint: "f",
    };
    let replaced = RecoveryIdentity {
        fingerprint: "g",
        ..agent
    };
    let receipt = RetainedOpenFields {
        effect_key: "agent:a:startup:7:open",
        request_digest: "digest",
        completed_at: "2026-11-11T00:00:00Z",
    };
    let retained = |agent, request, conversation| {
        recovery_open_retained(agent, request, receipt, receipt, conversation, "original")
    };
    assert!(retained(agent, agent, Some("original")));
    assert!(!retained(replaced, agent, Some("original")));
    assert!(!retained(agent, replaced, Some("original")));
    assert!(!retained(agent, agent, Some("foreign")));
    assert!(!retained(agent, agent, None));
}
