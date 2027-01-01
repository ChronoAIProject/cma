//! The Stop that an Agent Restart consumed, with real acceptances, receipts and leases.
use cma_core_store::{
    agent_control_receipt::{
        ControlOperation, ControlReceipt, ControlRequest, StoredControlReceipts, STOP_RECEIPT_FIELD,
    },
    agent_restart_predecessor::{
        matches_acceptance, predecessor_fields, qualified_restart_source, read_control_receipts,
        validate_predecessor, ACTIVE_RESTART_FIELD, FIELD,
    },
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{
            AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentRestartAcceptance,
            AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, AgentStopRequest,
        },
        Agent, AgentStatus, AgentStopReason,
    },
    AgentId, SandboxId, WorkspaceId, WorktreeId,
};
use layer3_adapter::{AgentCloseRequest, AgentProcessAction, AgentSlot};
use mongodb::bson::{deserialize_from_bson, doc, Document};

fn encode(
    stop: Option<&ControlReceipt>,
    stopped_at: &str,
    acceptance: &AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    let receipts = StoredControlReceipts {
        stop: stop.cloned(),
        delete: None,
    };
    predecessor_fields(Some(stopped_at), &receipts, acceptance)
}

const STOPPED: &str = "2026-01-01T00:00:00Z";

fn acceptance() -> AgentRestartAcceptance {
    let agent_id = AgentId("agent-fixture".into());
    AgentRestartAcceptance {
        operation_id: "restart-fixture".into(),
        agent_id: agent_id.clone(),
        worktree_id: WorktreeId("worktree-fixture".into()),
        revision: 7,
        accepted_at: "2026-01-01T00:01:00Z".into(),
        source: Some(AgentRestartSource {
            qualified_runtime: None,
            conversation_id: "conversation-fixture".into(),
            stop: AgentStopReceipt {
                agent_id,
                workspace_id: WorkspaceId("workspace-fixture".into()),
                runtime: AgentRuntimeLineage {
                    sandbox_id: SandboxId("sandbox-fixture".into()),
                    generation: 2,
                    home_identity: "a".repeat(43),
                    boot_id: "b".repeat(32),
                },
                operation_id: "stop-fixture".into(),
                originating_fence: 3,
                completed_at: STOPPED.into(),
            },
            worktree_revision: 1,
            workspace_revision: 2,
            sandbox_revision: 3,
        }),
        next_incarnation: 4,
        predecessor_stop_operation: "stop-fixture".into(),
    }
}

#[test]
fn restart_predecessor_matches_the_exact_typed_stop() {
    let mut accepted = acceptance();
    let row = encode(None, STOPPED, &accepted).unwrap();
    assert!(matches_acceptance(&row, &accepted));

    let stop = &mut accepted.source.as_mut().unwrap().stop;
    stop.runtime.boot_id = "c".repeat(32);
    assert!(!matches_acceptance(&row, &accepted));

    accepted.source = None;
    assert!(!matches_acceptance(&row, &accepted));
    assert!(matches!(
        encode(None, STOPPED, &accepted),
        Err(AgentControlStoreError::Conflict)
    ));
}

#[test]
fn scoped_restart_source_requires_the_admitted_stop_and_restart_authority() {
    let mut agent = super::retained_decisions::agent();
    let mut accepted = acceptance();
    let stop = ActiveOpLease::successor(
        None,
        accepted.predecessor_stop_operation.clone(),
        MajorOpKind::StopAgent,
        "fixture-owner".into(),
        0,
    )
    .unwrap();
    let restart = ActiveOpLease::successor(
        Some(&stop),
        accepted.operation_id.clone(),
        MajorOpKind::RestartAgent,
        "fixture-owner".into(),
        1_000,
    )
    .unwrap();
    let mut taken_over = restart
        .take_over("fixture-successor".into(), restart.lease_until_ms)
        .unwrap();
    assert!(taken_over.op_fence > taken_over.originating_fence());
    agent.status = AgentStatus::Restarting;
    agent.revision = accepted.revision;
    agent.conversation.runtime_generation = accepted.next_incarnation.checked_sub(1);
    accepted.agent_id = agent.id.clone();
    accepted.worktree_id = agent.worktree_id.clone();
    let source = accepted.source.as_mut().unwrap();
    agent.conversation.conversation_id = Some(source.conversation_id.clone());
    source.stop.agent_id = agent.id.clone();
    source.stop.workspace_id = agent.workspace_id.clone();
    source.stop.runtime.sandbox_id = agent.sandbox_id.clone();
    source.stop.originating_fence = stop.originating_fence();

    let mut row = encode(None, STOPPED, &accepted).unwrap();
    row.insert(ACTIVE_RESTART_FIELD, record_bson(&accepted).unwrap());
    row.insert("op_lease", record_bson(&restart).unwrap());
    validate_predecessor(&row, &agent, None, None).unwrap();
    row.remove("op_lease");
    assert!(validate_predecessor(&row, &agent, None, None).is_err());

    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        taken_over.phase = phase;
        assert_eq!(
            qualified_restart_source(&row, &agent, &taken_over, &accepted),
            accepted.source.as_ref()
        );

        for (field, mismatch) in [
            (
                "worktree",
                AgentRestartAcceptance {
                    worktree_id: WorktreeId("unrelated-worktree".into()),
                    ..accepted.clone()
                },
            ),
            (
                "zero revision",
                AgentRestartAcceptance {
                    revision: 0,
                    ..accepted.clone()
                },
            ),
            (
                "future revision",
                AgentRestartAcceptance {
                    revision: agent.revision + 1,
                    ..accepted.clone()
                },
            ),
            (
                "incarnation",
                AgentRestartAcceptance {
                    next_incarnation: accepted.next_incarnation + 1,
                    ..accepted.clone()
                },
            ),
        ] {
            let witnesses = encode(None, STOPPED, &mismatch).unwrap();
            assert!(matches_acceptance(&witnesses, &mismatch), "{field}");
            assert!(
                qualified_restart_source(&witnesses, &agent, &taken_over, &mismatch).is_none(),
                "{field}"
            );
        }

        let mut wrong_stop = accepted.clone();
        wrong_stop.predecessor_stop_operation = "unrelated-stop".into();
        assert!(qualified_restart_source(&row, &agent, &taken_over, &wrong_stop).is_none());
        wrong_stop.predecessor_stop_operation.clear();
        wrong_stop
            .source
            .as_mut()
            .unwrap()
            .stop
            .operation_id
            .clear();
        let witnesses = encode(None, STOPPED, &wrong_stop).unwrap();
        assert!(matches_acceptance(&witnesses, &wrong_stop));
        assert!(qualified_restart_source(&witnesses, &agent, &taken_over, &wrong_stop).is_none());

        for fence in [0, taken_over.originating_fence(), taken_over.op_fence] {
            let mut mismatch = accepted.clone();
            mismatch.source.as_mut().unwrap().stop.originating_fence = fence;
            let witnesses = encode(None, STOPPED, &mismatch).unwrap();
            assert!(matches_acceptance(&witnesses, &mismatch));
            assert!(
                qualified_restart_source(&witnesses, &agent, &taken_over, &mismatch).is_none(),
                "Stop fence {fence}"
            );
        }
    }
}

/// An Agent with the Restart that it accepted at this revision, after a Stop of its owner.
fn accepted_after_stop() -> (Agent, AgentRestartAcceptance, ControlReceipt) {
    let mut agent = super::retained_decisions::agent();
    let mut accepted = acceptance();
    let source = accepted.source.as_mut().unwrap();
    agent.conversation.conversation_id = Some(source.conversation_id.clone());
    agent.revision = 5;
    let request = AgentStopRequest {
        target: AgentControlTarget {
            agent_id: agent.id.clone(),
            worktree_id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            owner: agent.owner.clone(),
            expected_status: AgentStatus::Ready,
            expected_revision: 5,
        },
        reason: AgentStopReason::Owner,
        requested_at: "2025-12-31T23:59:00Z".into(),
    };
    let operation = ControlOperation::for_owner_request(ControlRequest::Stop(request)).unwrap();
    let mut scheduled = agent.clone();
    scheduled.revision = 6;
    let stored = operation.receipt_update(&scheduled).unwrap();
    let receipt: ControlReceipt =
        deserialize_from_bson(stored.get(STOP_RECEIPT_FIELD).unwrap().clone()).unwrap();
    source.stop.agent_id = agent.id.clone();
    source.stop.workspace_id = agent.workspace_id.clone();
    source.stop.runtime.sandbox_id = agent.sandbox_id.clone();
    source.stop.operation_id = operation.id().to_owned();
    accepted.agent_id = agent.id.clone();
    accepted.worktree_id = agent.worktree_id.clone();
    accepted.predecessor_stop_operation = operation.id().to_owned();
    agent.revision = accepted.revision + 1;
    (agent, accepted, receipt)
}

fn conflict(result: Result<Document, AgentControlStoreError>) -> bool {
    matches!(result, Err(AgentControlStoreError::Conflict))
}

#[test]
fn a_record_keeps_only_the_owner_stop_it_consumed() {
    let (agent, accepted, receipt) = accepted_after_stop();
    let row = encode(Some(&receipt), STOPPED, &accepted).unwrap();
    assert!(matches_acceptance(&row, &accepted));
    validate_predecessor(&row, &agent, None, None).unwrap();
    assert!(read_control_receipts(&row, &agent).unwrap().stop.is_none());

    let changed = |change: fn(&mut AgentStopRequest)| {
        let mut other = receipt.clone();
        let ControlRequest::Stop(request) = &mut other.request else {
            panic!("the fixture is a Stop");
        };
        change(request);
        encode(Some(&other), STOPPED, &accepted)
    };
    assert!(conflict(changed(
        |request| request.reason = AgentStopReason::Operator
    )));
    assert!(conflict(changed(
        |request| request.requested_at = "2026-01-01T00:00:01Z".into()
    )));
    assert!(conflict(changed(
        |request| request.requested_at = "soon".into()
    )));
    assert!(conflict(changed(|request| request
        .target
        .worktree_id
        .0
        .push('x'))));
    let mut other = receipt.clone();
    other.operation_id.push('x');
    assert!(conflict(encode(Some(&other), STOPPED, &accepted)));

    let mut consumed_delete = receipt.clone();
    let ControlRequest::Stop(stop) = &receipt.request else {
        panic!("the fixture is a Stop");
    };
    consumed_delete.request = ControlRequest::Delete(AgentDeleteRequest {
        target: stop.target.clone(),
        requested_at: stop.requested_at.clone(),
    });
    assert!(conflict(encode(Some(&consumed_delete), STOPPED, &accepted)));

    let both = StoredControlReceipts {
        stop: None,
        delete: Some(receipt.clone()),
    };
    assert!(conflict(predecessor_fields(
        Some(STOPPED),
        &both,
        &accepted
    )));
    let none = StoredControlReceipts {
        stop: None,
        delete: None,
    };
    assert!(conflict(predecessor_fields(None, &none, &accepted)));
    for stopped in ["2025-12-31T23:59:59Z", "2026-01-01T00:01:01Z", "soon"] {
        assert!(conflict(encode(None, stopped, &accepted)), "{stopped}");
    }
    for incarnation in [0, 1] {
        let mut first = accepted.clone();
        first.next_incarnation = incarnation;
        assert!(conflict(encode(None, STOPPED, &first)));
    }

    let mut foreign = agent;
    foreign.owner.0.push('x');
    assert!(validate_predecessor(&row, &foreign, None, None).is_err());
}

#[test]
fn a_later_control_comes_after_the_record() {
    let (agent, accepted, receipt) = accepted_after_stop();
    let row = encode(None, STOPPED, &accepted).unwrap();
    let mut later = receipt.clone();
    later.operation_id.push('x');
    for (scheduled, allowed) in [(7, false), (8, true)] {
        later.scheduled_revision = scheduled;
        let checked = [
            validate_predecessor(&row, &agent, Some(&later), None),
            validate_predecessor(&row, &agent, None, Some(&later)),
        ];
        assert!(checked.iter().all(|result| result.is_ok() == allowed));
    }
    later.operation_id = receipt.operation_id;
    assert!(validate_predecessor(&row, &agent, Some(&later), None).is_err());

    let changes: [fn(&mut Document); 6] = [
        |record| drop(record.insert("restart_revision", 9_i64)),
        |record| drop(record.insert("restart_revision", -1_i64)),
        |record| drop(record.insert("conversation_id", "other")),
        |record| drop(record.insert("provision_generation", 0_i64)),
        |record| drop(record.insert("closed_incarnation", 2_i64)),
        |record| drop(record.insert("close_operation_id", "numbered")),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = row.clone();
        change(other.get_document_mut(FIELD).unwrap());
        assert!(
            validate_predecessor(&other, &agent, None, None).is_err(),
            "{index}"
        );
    }
    validate_predecessor(&doc! {}, &agent, None, None).unwrap();
}

#[test]
fn an_older_record_names_its_exact_close() {
    let (mut agent, accepted, receipt) = accepted_after_stop();
    let close = AgentCloseRequest::new(
        AgentProcessAction::Close.operation_id(agent.id.as_str(), 3),
        AgentSlot::new(agent.id.as_str()),
    );
    let mut row = encode(Some(&receipt), STOPPED, &accepted).unwrap();
    let record = row.get_document_mut(FIELD).unwrap();
    record.remove("stop_evidence");
    record.remove("stopped_at");
    record.insert("close_operation_id", &close.operation_id);
    record.insert("close_request_sha256", &close.request_sha256);
    validate_predecessor(&row, &agent, None, None).unwrap();
    assert!(!matches_acceptance(&row, &accepted));
    for field in ["close_operation_id", "close_request_sha256", "stop"] {
        let mut other = row.clone();
        other.get_document_mut(FIELD).unwrap().remove(field);
        assert!(
            validate_predecessor(&other, &agent, None, None).is_err(),
            "{field}"
        );
    }
    // At its own revision an older record belongs only to a starting Agent.
    agent.revision = accepted.revision;
    for (status, allowed) in [(AgentStatus::Ready, false), (AgentStatus::Starting, true)] {
        agent.status = status;
        assert_eq!(
            validate_predecessor(&row, &agent, None, None).is_ok(),
            allowed
        );
    }
}

#[test]
fn a_later_runtime_keeps_the_home_of_the_stop() {
    let (mut agent, mut accepted, _) = accepted_after_stop();
    agent.status = AgentStatus::Restarting;
    agent.revision = accepted.revision;
    agent.conversation.runtime_generation = Some(3);
    let mut lease = ActiveOpLease::successor(
        None,
        accepted.operation_id.clone(),
        MajorOpKind::RestartAgent,
        "worker".into(),
        1_000,
    )
    .unwrap();
    lease.op_fence = 8;
    let lease = lease
        .take_over("fixture-successor".into(), lease.lease_until_ms)
        .unwrap();
    assert_eq!((lease.originating_fence(), lease.op_fence), (8, 9));
    let stop = accepted.source.as_ref().unwrap().stop.runtime.clone();
    let mut qualified = |runtime: Option<AgentRuntimeLineage>| {
        accepted.source.as_mut().unwrap().qualified_runtime = runtime;
        let row = encode(None, STOPPED, &accepted).unwrap();
        qualified_restart_source(&row, &agent, &lease, &accepted).is_some()
    };
    let later = AgentRuntimeLineage {
        generation: stop.generation + 1,
        boot_id: "c".repeat(32),
        ..stop.clone()
    };
    assert!(qualified(None));
    assert!(qualified(Some(later.clone())));
    let changes: [fn(&mut AgentRuntimeLineage); 5] = [
        |runtime| runtime.generation -= 1,
        |runtime| runtime.boot_id.clear(),
        |runtime| runtime.boot_id = "b".repeat(32),
        |runtime| runtime.home_identity.push('x'),
        |runtime| runtime.sandbox_id.0.push('x'),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = later.clone();
        change(&mut other);
        assert!(!qualified(Some(other)), "{index}");
    }
}
