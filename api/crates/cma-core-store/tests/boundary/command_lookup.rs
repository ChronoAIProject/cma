use cma_core_store::{
    command_lookup::{filter, read_checked, rules::*, CutoffVerification},
    command_records,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    operation_keys::DeterministicKeyTree,
    sandbox::agent_io::{
        AdmissionReceipt, AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision,
        AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentOwner, AgentResponseStatus,
        AgentSourceKind, CommandLedgerError, TargetedControlBinding, TargetedResponse,
        AGENT_IO_SCHEMA_VERSION,
    },
    AgentId, SubjectId,
};
use mongodb::bson::{doc, Document};
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn each_command_lookup_uses_only_its_original_stored_key() {
    assert_eq!(filter(Lookup::Id("cmd")), doc! {"_id": "cmd"});
    assert_eq!(
        filter(Lookup::ExternalEvent("event")),
        doc! {"external_event_key": "event"}
    );
    let admission = filter(Lookup::Admission {
        scope: "scope-value",
        key_sha256: "digest",
    });
    assert_eq!(
        admission,
        doc! {"scope": "scope-value", "key_sha256": "digest"}
    );
    assert_eq!(
        admission.keys().map(String::as_str).collect::<Vec<_>>(),
        ["scope", "key_sha256"]
    );
}

#[test]
fn cancellation_coordinates_are_strictly_positive_signed_values() {
    assert_eq!(positive_coordinate(Some(1)), Some(1));
    assert_eq!(positive_coordinate(Some(i64::MAX)), Some(i64::MAX as u64));
    assert_eq!(positive_coordinate(Some(0)), None);
    assert_eq!(positive_coordinate(Some(-1)), None);
    assert_eq!(positive_coordinate(None), None);
}

#[test]
fn orphan_cutoff_and_mismatched_stop_authority_refuse() {
    assert_eq!(cancellation_presence(false, false, false), Sidecar::Absent);
    assert_eq!(cancellation_presence(false, true, false), Sidecar::Corrupt);
    assert_eq!(cancellation_presence(false, false, true), Sidecar::Corrupt);
    assert_eq!(cancellation_presence(true, false, true), Sidecar::Validate);
    let expected = ExpectedCancel {
        turn: 5,
        deadline: "time",
        operation: "stop",
        generation: 3,
    };
    let stored = CancelEvidence {
        interrupt: true,
        turn: Some(5),
        deadline: Some("time"),
        operation: Some("stop"),
        dispatch_generation: Some(3),
    };
    assert!(authority_matches(expected, stored));
    assert!(authority_matches(
        expected,
        CancelEvidence {
            dispatch_generation: None,
            ..stored
        }
    ));
    assert!(!authority_matches(
        expected,
        CancelEvidence {
            dispatch_generation: Some(4),
            ..stored
        }
    ));
    assert!(!authority_matches(
        expected,
        CancelEvidence {
            operation: Some("other"),
            ..stored
        }
    ));
}

#[test]
fn completed_stop_needs_a_cutoff_past_every_retained_point() {
    assert_eq!(
        outcome_plan(false, OutcomeField::Missing),
        OutcomePlan::Absent
    );
    assert_eq!(
        outcome_plan(false, OutcomeField::Document),
        OutcomePlan::Unexpected
    );
    assert_eq!(
        outcome_plan(true, OutcomeField::Malformed),
        OutcomePlan::Repair
    );
    assert_eq!(
        outcome_plan(true, OutcomeField::Document),
        OutcomePlan::Validate
    );
    let expected = ExpectedCutoff {
        operation: "stop",
        turn: 5,
        generation: 3,
        admitted: 6,
        dispatched: Some(8),
        observed: Some(11),
    };
    let stored = OutcomeEvidence {
        operation: Some("stop"),
        fence: Some(2),
        cursor: Some(12),
        turn: Some(5),
        generation: Some(3),
        valid_time: true,
    };
    assert!(cutoff_matches(expected, stored));
    assert!(!cutoff_matches(
        expected,
        OutcomeEvidence {
            cursor: Some(11),
            ..stored
        }
    ));
    assert!(!cutoff_matches(
        expected,
        OutcomeEvidence {
            fence: Some(0),
            ..stored
        }
    ));
    assert!(!cutoff_matches(
        expected,
        OutcomeEvidence {
            turn: Some(6),
            ..stored
        }
    ));
}

#[tokio::test]
async fn checked_read_only_returns_the_decoded_command_after_cutoff_verification() {
    struct Port {
        checks: AtomicUsize,
        refusal: Option<CommandLedgerError>,
    }

    fn verify<'a>(
        port: &'a Port,
        command: &'a AdmittedAgentCommand,
        binding: &'a TargetedControlBinding,
        cutoff: &'a Document,
    ) -> CutoffVerification<'a> {
        Box::pin(async move {
            port.checks.fetch_add(1, Ordering::Relaxed);
            assert_eq!(command.receipt.envelope.command_id, binding.command_id);
            assert_eq!(cutoff.get_i64("event_cursor").unwrap(), 10);
            match &port.refusal {
                Some(CommandLedgerError::Unavailable) => Err(CommandLedgerError::Unavailable),
                _ => Ok(()),
            }
        })
    }

    let command_id = AgentCommandId::generate();
    let agent_id = AgentId("fixture-agent".into());
    let owner = SubjectId::new("fixture-owner");
    let command = AgentCommand::Interrupt;
    let target = TargetedResponse {
        response_id: AgentResponseId::generate(),
        turn_sequence: 5,
    };
    let binding = TargetedControlBinding {
        schema_version: 1,
        command_id: command_id.clone(),
        request_fingerprint: target.fingerprint(&agent_id, 8, &command).unwrap(),
        response_id: target.response_id,
        response_command_id: AgentCommandId::generate(),
        turn_sequence: 5,
        expected_agent_revision: 8,
        agent_created_at: "2026-01-01T00:00:00Z".into(),
    };
    let deadline = "2026-01-01T00:01:00Z";
    let record = AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: command_id.clone(),
                agent_id: agent_id.clone(),
                owner: AgentOwner::Person {
                    subject: owner.clone(),
                },
                actor: AgentActor::Human { subject: owner },
                source: AgentCommandSource {
                    kind: AgentSourceKind::UserInterface,
                    reference: "fixture".into(),
                },
                correlation_id: "fixture".into(),
                request_fingerprint: command.fingerprint().unwrap(),
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "fixture-authority".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command,
            },
            response_id: None,
            admitted_at: "2026-01-01T00:00:00Z".into(),
            agent_order: 1,
            event_cursor: 7,
        },
        key_sha256: "a".repeat(64),
        queue_deadline: deadline.into(),
        status: AgentResponseStatus::Completed,
        revision: 8,
        target_turn: Some(5),
        work: Default::default(),
    };
    let operation = DeterministicKeyTree::new(agent_id.as_str(), command_id.as_str(), 2)
        .supervisor_operation_key("cancel_turn");
    let mut row = command_records::document(&record, 1).unwrap();
    let context = Port {
        checks: AtomicUsize::new(0),
        refusal: None,
    };
    assert_eq!(
        read_checked(&row, 1, &context, |_| false, verify)
            .await
            .unwrap(),
        record
    );
    assert!(matches!(
        read_checked(&row, 1, &context, |_| true, verify).await,
        Err(CommandLedgerError::Corrupt)
    ));

    row.insert(
        "explicit_control",
        mongodb::bson::serialize_to_bson(&binding).unwrap(),
    );
    row.insert("turn_cancel", doc! {
        "fence": 2_i64, "runtime_generation": 3_i64, "turn_sequence": 5_i64, "deadline": deadline, "op_key": operation.as_str(),
    });
    assert!(matches!(
        read_checked(&row, 1, &context, |_| false, verify).await,
        Err(CommandLedgerError::Corrupt)
    ));
    assert_eq!(context.checks.load(Ordering::Relaxed), 0);
    row.insert(
        "turn_cancel_outcome",
        doc! {
            "op_id": operation.as_str(), "op_fence": 2_i64, "event_cursor": 10_i64,
            "turn_sequence": 5_i64, "runtime_generation": 3_i64, "at": "2026-01-01T00:00:03Z",
        },
    );
    assert_eq!(
        read_checked(&row, 1, &context, |_| unreachable!(), verify)
            .await
            .unwrap(),
        record
    );
    assert_eq!(context.checks.load(Ordering::Relaxed), 1);

    let unavailable = Port {
        checks: AtomicUsize::new(0),
        refusal: Some(CommandLedgerError::Unavailable),
    };
    assert!(matches!(
        read_checked(&row, 1, &unavailable, |_| false, verify).await,
        Err(CommandLedgerError::Unavailable)
    ));
    assert_eq!(unavailable.checks.load(Ordering::Relaxed), 1);
}
