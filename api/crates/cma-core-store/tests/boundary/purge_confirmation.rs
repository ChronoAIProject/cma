use cma_core_store::operation_rules::purge_confirmation::*;
use mongodb::bson::{Document, doc};

#[test]
fn purge_header_and_receiver_keep_original_authority() {
    let settled = doc! {"operation_id": "op-fixture", "observation_generation": 2_i64};
    let foreign = doc! {"operation_id": "foreign", "observation_generation": 2_i64};
    let header = PurgeHeader {
        operation: "op-fixture",
        observation_generation: 2,
        agent_revision: 3,
        authority: 6,
        agent_fence: 5,
        originating_fence: 4,
    };
    let same = |left: &Document, right: &Document| left == right;
    assert!(purge_header_matches(&settled, &settled, header, same));
    assert!(!purge_header_matches(&foreign, &settled, header, same));
    for stale in [
        PurgeHeader {
            operation: "",
            ..header
        },
        PurgeHeader {
            observation_generation: 0,
            ..header
        },
        PurgeHeader {
            observation_generation: 4,
            ..header
        },
        PurgeHeader {
            authority: 5,
            ..header
        },
        PurgeHeader {
            agent_fence: u64::MAX,
            authority: u64::MAX,
            ..header
        },
        PurgeHeader {
            originating_fence: 0,
            ..header
        },
        PurgeHeader {
            originating_fence: 6,
            ..header
        },
    ] {
        assert!(!purge_header_matches(&settled, &settled, stale, same));
    }
    let origin = PurgeOrigin {
        stored_fence: 4,
        signed_fence: 4,
        receiver_sandbox: "sandbox",
        agent_sandbox: "sandbox",
        receiver_workspace: Some("workspace"),
        agent_workspace: "workspace",
        home: "home",
        boot: "boot",
    };
    assert!(purge_origin_matches(origin));
    for other in [
        PurgeOrigin {
            stored_fence: 5,
            ..origin
        },
        PurgeOrigin {
            receiver_sandbox: "other",
            ..origin
        },
        PurgeOrigin {
            receiver_workspace: None,
            ..origin
        },
        PurgeOrigin {
            receiver_workspace: Some("other"),
            ..origin
        },
        PurgeOrigin { home: "", ..origin },
        PurgeOrigin { boot: "", ..origin },
    ] {
        assert!(!purge_origin_matches(other));
    }
    assert!(purge_boot_matches("boot", "boot", "runtime"));
    assert!(!purge_boot_matches("other", "boot", "runtime"));
    assert!(!purge_boot_matches("boot", "boot", ""));
    assert!(purge_runtime_matches("runtime", "runtime", 7));
    assert!(!purge_runtime_matches("other", "runtime", 7));
    assert!(!purge_runtime_matches("runtime", "runtime", 0));
    assert!(purge_generation_matches(7, 7, 3));
    assert!(!purge_generation_matches(6, 7, 3));
    assert!(!purge_generation_matches(7, 7, 0));
}

#[test]
fn purge_fields_keep_each_original_refusal() {
    for (field, expected) in [
        (
            PurgeField::OwnerEpoch {
                observed: 3,
                expected: 3,
            },
            true,
        ),
        (
            PurgeField::OwnerEpoch {
                observed: 2,
                expected: 3,
            },
            false,
        ),
        (PurgeField::OwnerMember("member"), true),
        (PurgeField::OwnerMember(""), false),
        (
            PurgeField::ActionKey {
                observed: "key",
                expected: "key",
            },
            true,
        ),
        (
            PurgeField::ActionKey {
                observed: "other",
                expected: "key",
            },
            false,
        ),
        (
            PurgeField::AuthorityFence {
                observed: 6,
                expected: 6,
            },
            true,
        ),
        (
            PurgeField::AuthorityFence {
                observed: 5,
                expected: 6,
            },
            false,
        ),
        (PurgeField::Kind("agent_slot"), true),
        (PurgeField::Kind("allocation"), false),
        (
            PurgeField::Slot {
                observed: "agent",
                expected: "agent",
            },
            true,
        ),
        (
            PurgeField::Slot {
                observed: "other",
                expected: "agent",
            },
            false,
        ),
        (PurgeField::SurvivingProcesses(0), true),
        (PurgeField::SurvivingProcesses(1), false),
    ] {
        assert_eq!(purge_field_matches(field), expected);
    }
}

#[test]
fn purge_records_preserve_exact_log_event_and_failure_time() {
    use layer2_core::AgentId;
    use layer2_core::sandbox::{
        AgentLogKind, AgentStatus, SandboxEventKind, agent_io::CommandFailureCode,
    };

    let from = AgentStatus::Starting;
    let to = AgentStatus::Failed;
    let expected_kind = AgentLogKind::StatusChanged { from, to };
    let wrong_kind = AgentLogKind::StatusChanged {
        from: AgentStatus::Restarting,
        to,
    };
    let agent = AgentId("agent".into());
    let log = PurgeLog {
        agent: agent.as_str(),
        expected_agent: agent.as_str(),
        sequence: 2,
        last_sequence: 2,
        kind: &expected_kind,
        expected_kind: &expected_kind,
    };
    assert!(purge_log_matches(&log, |actual, expected| actual == expected));
    let stale = PurgeLog { sequence: 3, ..log };
    assert!(!purge_log_matches(&stale, |_, _| panic!(
        "stale log reaches no kind check"
    )));
    let foreign = PurgeLog {
        kind: &wrong_kind,
        ..log
    };
    assert!(!purge_log_matches(&foreign, |actual, expected| actual == expected));

    let kind = SandboxEventKind::AgentStatusChanged {
        agent_id: agent.clone(),
        from,
        to,
    };
    let different = SandboxEventKind::AgentStatusChanged {
        agent_id: AgentId("other".into()),
        from,
        to,
    };
    let event = PurgeEvent {
        sandbox: "sandbox",
        expected_sandbox: "sandbox",
        sequence: 7,
        kind: &kind,
        agent: &agent,
    };
    let same = |kind: &SandboxEventKind, agent: &AgentId| {
        *kind
            == SandboxEventKind::AgentStatusChanged {
                agent_id: agent.clone(),
                from,
                to,
            }
    };
    assert!(purge_event_matches(&event, same));
    let stale = PurgeEvent {
        sandbox: "other",
        ..event
    };
    assert!(!purge_event_matches(&stale, |_, _| panic!(
        "foreign sandbox reaches no kind check"
    )));
    let foreign = PurgeEvent {
        kind: &different,
        ..event
    };
    assert!(!purge_event_matches(&foreign, same));

    let unavailable = CommandFailureCode::AgentUnavailable;
    let other = CommandFailureCode::RuntimeUnavailable;
    let observed_at = String::from("2027-01-02T13:00:00Z");
    for (code, log, event, valid) in [
        (
            &unavailable,
            observed_at.as_str(),
            observed_at.as_str(),
            true,
        ),
        (&other, observed_at.as_str(), observed_at.as_str(), false),
        (&unavailable, "earlier", observed_at.as_str(), false),
        (&unavailable, observed_at.as_str(), "later", false),
    ] {
        let result = purge_failure_time(
            code,
            &unavailable,
            |left, right| left == right,
            observed_at.clone(),
            log,
            event,
        );
        assert_eq!(result, valid.then(|| observed_at.clone()));
    }
}
