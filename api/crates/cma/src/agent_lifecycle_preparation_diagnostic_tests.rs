use super::*;
use layer2_core::sandbox::TypedFailure;

const FAILED_AT: &str = "2026-11-04T00:00:00Z";

fn failure_fixture() -> (Agent, AgentLogEntry, i64) {
    let mut agent = crate::auth::test_resources::agent(
        "agt_fixture",
        "wkt_fixture",
        "wks_fixture",
        "sbx_fixture",
        "owner",
        AgentStatus::Failed,
    );
    agent.ready_at = None;
    agent.conversation.last_seq = 7;
    agent.updated_at = FAILED_AT.into();
    agent.failure = Some(TypedFailure {
        class: "agent_startup_refused".into(),
        detail: "private diagnostic fixture".into(),
    });
    let entry = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: FAILED_AT.into(),
        kind: AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        },
    };
    let operation_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(FAILED_AT).unwrap()).unwrap() * 1000 + 180;
    (agent, entry, operation_ms)
}

#[test]
fn preparation_diagnostic_uses_the_proven_startup_outcome_and_public_failure_text() {
    let (mut agent, entry, operation_ms) = failure_fixture();
    assert_eq!(
        preparation_diagnostic(&agent, &entry, operation_ms).as_deref(),
        Some("agent_startup_refused: The receiver refused the admitted Agent startup.")
    );
    agent.failure.as_mut().unwrap().class = "agent_startup_deadline".into();
    assert_eq!(
        preparation_diagnostic(&agent, &entry, operation_ms).as_deref(),
        Some("agent_startup_deadline: The admitted Agent startup deadline elapsed.")
    );

    agent.failure.as_mut().unwrap().class = "private category fixture".into();
    assert_eq!(preparation_diagnostic(&agent, &entry, operation_ms), None);
}

#[test]
fn preparation_diagnostic_requires_matching_prepublication_failure_evidence() {
    let (agent, mut entry, operation_ms) = failure_fixture();
    assert_eq!(
        preparation_diagnostic(&agent, &entry, operation_ms - 1000),
        None
    );

    let mut published = agent.clone();
    published.ready_at = Some(FAILED_AT.into());
    assert_eq!(
        preparation_diagnostic(&published, &entry, operation_ms),
        None
    );

    let mut newer = agent.clone();
    newer.conversation.last_seq += 1;
    assert_eq!(preparation_diagnostic(&newer, &entry, operation_ms), None);

    entry.agent_id = AgentId("agt_other".into());
    assert_eq!(preparation_diagnostic(&agent, &entry, operation_ms), None);
    entry.agent_id = agent.id.clone();
    let mut missing_failure = agent.clone();
    missing_failure.failure = None;
    assert_eq!(
        preparation_diagnostic(&missing_failure, &entry, operation_ms),
        None
    );

    entry.kind = AgentLogKind::StatusChanged {
        from: AgentStatus::Stopping,
        to: AgentStatus::Failed,
    };
    assert_eq!(preparation_diagnostic(&agent, &entry, operation_ms), None);
}
