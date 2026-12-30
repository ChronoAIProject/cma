use cma_core_store::command_worker_claim::{check_parent, rules::*, select_ready};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::agent_io::{
        AdmissionReceipt, AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision,
        AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentOwner, AgentResponseStatus,
        AgentSourceKind, AGENT_IO_SCHEMA_VERSION,
    },
    AgentId, SubjectId,
};
use std::cell::RefCell;

#[test]
fn stale_work_does_not_hold_the_lane_and_controls_can_pass_a_hold() {
    assert_eq!(
        candidate(false, true, true, true),
        Candidate::Skip {
            message_held: false
        }
    );
    assert_eq!(
        candidate(true, false, false, false),
        Candidate::Check { message_held: true }
    );
    assert_eq!(
        candidate(true, false, false, true),
        Candidate::Skip { message_held: true }
    );
    assert_eq!(
        candidate(false, false, true, true),
        Candidate::Skip { message_held: true }
    );
    assert_eq!(
        candidate(false, false, false, true),
        Candidate::Check {
            message_held: false
        }
    );
}

#[tokio::test]
async fn unmatched_parent_write_requires_presence_read() {
    assert_eq!(parent_fence(false), Parent::ReadPresence);
    assert_eq!(parent_fence(true), Parent::Current);
    for (matched, missing, expected, calls) in [
        (Ok(true), Ok(false), Ok(true), &["write"][..]),
        (Ok(false), Ok(true), Ok(true), &["write", "read"][..]),
        (Ok(false), Ok(false), Ok(false), &["write", "read"][..]),
        (
            Ok(false),
            Err("read failed"),
            Err("read failed"),
            &["write", "read"][..],
        ),
        (
            Err("write failed"),
            Ok(true),
            Err("write failed"),
            &["write"][..],
        ),
    ] {
        let recorded = RefCell::new(Vec::new());
        let result = check_parent(
            &recorded,
            |port| async move {
                port.borrow_mut().push("write");
                matched.map(|matched| (port, matched))
            },
            |port| async move {
                port.borrow_mut().push("read");
                missing
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(recorded.into_inner(), calls);
    }
}

#[test]
fn observed_claim_requires_exact_command_and_revision() {
    let next = || SelectedCommand {
        id: "cmd",
        revision: 8,
    };
    assert!(observed_claim(None, next()));
    assert!(observed_claim(
        Some(ObservedCommand {
            id: "cmd",
            revision: 8
        }),
        next()
    ));
    assert!(!observed_claim(
        Some(ObservedCommand {
            id: "cmd",
            revision: 7
        }),
        next()
    ));
    assert!(!observed_claim(
        Some(ObservedCommand {
            id: "other",
            revision: 8
        }),
        next()
    ));
}

#[test]
fn only_exact_unexpired_interrupt_may_claim() {
    assert!(interrupt_claim(true, true, false));
    assert!(!interrupt_claim(true, true, true));
    assert!(!interrupt_claim(false, true, false));
    assert!(!interrupt_claim(true, false, false));
}

#[test]
fn guarded_write_conflict_precedes_a_missing_audit() {
    assert_eq!(
        interrupt_writes(None, Some(1), false),
        InterruptWrites::Conflict
    );
    assert_eq!(
        interrupt_writes(Some(1), None, false),
        InterruptWrites::Conflict
    );
    assert_eq!(
        interrupt_writes(Some(0), Some(1), true),
        InterruptWrites::Conflict
    );
    assert_eq!(
        interrupt_writes(Some(1), Some(2), true),
        InterruptWrites::Conflict
    );
    assert_eq!(
        interrupt_writes(Some(1), Some(1), false),
        InterruptWrites::MissingAudit
    );
    assert_eq!(
        interrupt_writes(Some(1), Some(1), true),
        InterruptWrites::Applied
    );
}

#[test]
fn orphan_selection_retains_queue_order_and_the_exact_row() {
    fn row(order: u64, status: AgentResponseStatus) -> AdmittedAgentCommand {
        let command = AgentCommand::message("fixture");
        let owner = SubjectId::new("fixture-owner");
        AdmittedAgentCommand {
            queued_input: None,
            receipt: AdmissionReceipt {
                envelope: AgentCommandEnvelope {
                    continuation: None,
                    schema_version: AGENT_IO_SCHEMA_VERSION,
                    command_id: AgentCommandId::generate(),
                    agent_id: AgentId("fixture-agent".into()),
                    owner: AgentOwner::Person {
                        subject: owner.clone(),
                    },
                    actor: AgentActor::Human { subject: owner },
                    source: AgentCommandSource {
                        kind: AgentSourceKind::UserInterface,
                        reference: "fixture-reference".into(),
                    },
                    correlation_id: "fixture-correlation".into(),
                    request_fingerprint: command.fingerprint().unwrap(),
                    authorization: AgentAuthorizationRevision {
                        replay_principal: None,
                        authority_id: "fixture-authority".into(),
                        policy_revision: 1,
                        grant_revision: None,
                    },
                    command,
                },
                response_id: Some(AgentResponseId::generate()),
                admitted_at: "2026-01-01T00:00:00Z".into(),
                agent_order: order,
                event_cursor: 0,
            },
            key_sha256: "a".repeat(64),
            queue_deadline: "2026-01-01T00:01:00Z".into(),
            status,
            revision: 1,
            target_turn: None,
            work: Default::default(),
        }
    }

    let first = row(1, AgentResponseStatus::Completed);
    let second = row(2, AgentResponseStatus::Queued);
    let third = row(3, AgentResponseStatus::Queued);
    let stored = vec![
        (third, "later"),
        (first, "completed"),
        (second.clone(), "selected"),
    ];
    assert_eq!(
        select_ready(stored, None, "2026-01-01T00:00:30Z"),
        Some((second, "selected")),
    );
    assert!(select_ready::<()>(Vec::new(), None, "2026-01-01T00:00:30Z").is_none());
}
