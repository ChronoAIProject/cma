//! The stored work of an accepted Restart, with real rows, ledgers and Opens.
use cma_core_store::{
    agent_control_receipt::StoredControlReceipts,
    agent_control_receipt::{ControlOperation, ControlRequest},
    agent_restart_predecessor::{
        predecessor_fields, ACTIVE_RESTART_FIELD, FIELD as PREDECESSOR_FIELD,
    },
    agent_restart_work::{
        decode_recorded_open, encode_acceptance, read_restart_record, read_teardown, read_work,
        receipt_key, restart_operation_id, valid_open, DISPATCH_FIELD, TEARDOWN_FIELD,
    },
    restart_acceptance_receipt, DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{
            AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentRestartAcceptance,
            AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, AgentStopRequest,
            SandboxStoreError,
        },
        Agent, AgentCleanupDebt, AgentEffect, AgentStatus, AgentStopReason, AgentWorkReceipt,
    },
    OperationClaim, SandboxId, SubjectId,
};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, AgentSlot, RuntimeOptions};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document};
use std::time::{Duration, SystemTime};

fn binary(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}

fn decode(
    claim: &OperationClaim,
    row: &Document,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    restart_acceptance_receipt::decode(claim, row, DOCUMENT_SCHEMA_VERSION, || {
        restart_operation_id(claim)
    })
}

#[test]
fn historical_acceptance_replays_the_original_outcome_metadata() {
    let claim = OperationClaim::new(
        SubjectId::new("synthetic-owner"),
        "agent:owner-restart:synthetic-agent",
        "synthetic-restart-key",
        [0x12; 32],
        SystemTime::UNIX_EPOCH,
        Duration::ZERO,
    );
    let original_operation = restart_operation_id(&claim);
    let outcome = serde_json::json!({
        "operation_id": original_operation,
        "agent_id": "synthetic-agent",
        "worktree_id": "synthetic-worktree",
        "revision": 7,
        "accepted_at": "2026-01-01T00:00:00Z",
        "next_incarnation": 3,
        "predecessor_stop_operation": "ctl_a1b2",
        "source": {
            "conversation_id": "retained-conversation",
            "runtime": {
                "runtime": {"sandbox_id": "synthetic-sandbox", "generation": 1, "home_identity": "synthetic-home"},
                "boot_id": "0123456789abcdef0123456789abcdef"
            },
            "predecessor_open": {"step": "open_conversation", "operation_id": "old-open", "request_sha256": "before", "completed_at": "2025-12-31T23:59:57Z"},
            "predecessor_close": {"step": "close_process", "operation_id": "old-close", "request_sha256": "after", "completed_at": "2025-12-31T23:59:59Z"},
            "worktree_revision": 4,
            "workspace_revision": 5,
            "sandbox_revision": 6
        }
    });
    let mut row = doc! {
        "_id": receipt_key(&claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "fingerprint": binary(claim.fingerprint().to_vec()),
        "outcome": binary(serde_json::to_vec(&outcome).unwrap()),
    };
    let accepted = decode(&claim, &row).unwrap();
    assert_eq!(accepted.operation_id, original_operation);
    assert_eq!(accepted.revision, 7);
    assert_eq!(accepted.next_incarnation, 3);
    assert_eq!(accepted.predecessor_stop_operation, "ctl_a1b2");
    assert!(accepted.source.is_none());
    row.insert("fingerprint", binary(vec![0x34; 32]));
    assert_eq!(decode(&claim, &row), Err(AgentControlStoreError::Conflict));
}

#[test]
fn numbered_open_keeps_its_original_identity_after_the_receiver_cutover() {
    let agent = super::retained_decisions::agent();
    let retained = AgentRuntimeLineage {
        sandbox_id: agent.sandbox_id.clone(),
        generation: 3,
        home_identity: "a".repeat(43),
        boot_id: "b".repeat(32),
    };
    let open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(agent.id.as_str(), 2),
        RuntimeOptions {
            slot: AgentSlot::new(agent.id.as_str()),
            working_directory: "/home/cma/project/.worktrees/fixture".into(),
            home_directory: "/home/cma/.cma/agents/fixture/home".into(),
            ..RuntimeOptions::default()
        },
        Some("retained-conversation".into()),
    );
    let current = mongodb::bson::serialize_to_document(&open).unwrap();
    assert_eq!(
        decode_recorded_open(&Bson::Document(current.clone()), &agent, None).unwrap(),
        open
    );
    let mut historical = current;
    historical.insert(
        "restart_runtime",
        doc! {
            "runtime": {
                "sandbox_id": agent.sandbox_id.as_str(),
                "generation": 3_i64,
                "home_identity": &retained.home_identity,
            },
            "boot_id": &retained.boot_id,
        },
    );
    let historical = Bson::Document(historical);
    let decoded = decode_recorded_open(&historical, &agent, Some(&retained)).unwrap();
    assert_eq!(decoded, open);
    assert_eq!(
        AgentProcessAction::Open.incarnation(agent.id.as_str(), &decoded.operation_id),
        Some(2)
    );

    let stale_lineages = [
        AgentRuntimeLineage {
            sandbox_id: SandboxId("sbx_other".into()),
            ..retained.clone()
        },
        AgentRuntimeLineage {
            boot_id: "c".repeat(32),
            ..retained.clone()
        },
        AgentRuntimeLineage {
            generation: retained.generation + 1,
            ..retained.clone()
        },
        AgentRuntimeLineage {
            home_identity: "b".repeat(43),
            ..retained
        },
    ];
    assert!(matches!(
        decode_recorded_open(&historical, &agent, None),
        Err(SandboxStoreError::Conflict)
    ));
    for stale in &stale_lineages {
        assert!(matches!(
            decode_recorded_open(&historical, &agent, Some(stale)),
            Err(SandboxStoreError::Conflict)
        ));
    }
}

pub(super) const STOPPED: &str = "2026-01-01T00:00:00Z";

/// A restarting Agent with its lease and the acceptance that it runs.
pub(super) fn restarting() -> (Agent, ActiveOpLease, AgentRestartAcceptance) {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Restarting;
    agent.requested_stop_reason = None;
    agent.revision = 9;
    agent.conversation.conversation_id = Some("kept-conversation".into());
    agent.conversation.runtime_generation = Some(3);
    agent.work.cleanup_debt.clear();
    agent.work.receipts.clear();
    let mut lease = ActiveOpLease::successor(
        None,
        "running-restart".into(),
        MajorOpKind::RestartAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    lease.op_fence = 8;
    let lease = lease
        .take_over("second-member".into(), lease.lease_until_ms)
        .unwrap();
    assert_eq!((lease.originating_fence(), lease.op_fence), (8, 9));
    let stop = AgentStopReceipt {
        agent_id: agent.id.clone(),
        workspace_id: agent.workspace_id.clone(),
        runtime: AgentRuntimeLineage {
            sandbox_id: agent.sandbox_id.clone(),
            generation: 3,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        },
        operation_id: "consumed-stop".into(),
        originating_fence: 5,
        completed_at: STOPPED.into(),
    };
    let accepted = AgentRestartAcceptance {
        operation_id: lease.op_id.clone(),
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        revision: 7,
        accepted_at: "2026-01-01T00:01:00Z".into(),
        next_incarnation: 4,
        predecessor_stop_operation: stop.operation_id.clone(),
        source: Some(AgentRestartSource {
            conversation_id: "kept-conversation".into(),
            stop,
            qualified_runtime: None,
            worktree_revision: 1,
            workspace_revision: 1,
            sandbox_revision: 1,
        }),
    };
    (agent, lease, accepted)
}

pub(super) fn restart_row(lease: &ActiveOpLease, accepted: &AgentRestartAcceptance) -> Document {
    let none = StoredControlReceipts {
        stop: None,
        delete: None,
    };
    let mut row = predecessor_fields(Some(STOPPED), &none, accepted).unwrap();
    row.insert(ACTIVE_RESTART_FIELD, record_bson(accepted).unwrap());
    row.insert("op_lease", record_bson(lease).unwrap());
    row
}

pub(super) fn next_open(
    agent: &Agent,
    incarnation: u64,
    conversation: Option<&str>,
) -> AgentOpenRequest {
    AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(agent.id.as_str(), incarnation),
        RuntimeOptions {
            slot: AgentSlot::new(agent.id.as_str()),
            working_directory: "/home/cma/project/.worktrees/fixture".into(),
            home_directory: "/home/cma/.cma/agents/fixture/home".into(),
            ..RuntimeOptions::default()
        },
        conversation.map(str::to_owned),
    )
}

fn conflict<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

fn corrupt<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Corrupt(_)))
}

#[test]
fn a_restart_receipt_is_found_by_its_claim() {
    let claim = |key: &str, fingerprint: u8| {
        OperationClaim::new(
            SubjectId::new("owner"),
            "agent:owner-restart:agent",
            key,
            [fingerprint; 32],
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        )
    };
    let first = claim("first-restart-key", 1);
    let (_, _, mut accepted) = restarting();
    accepted.operation_id = restart_operation_id(&first);
    assert!(accepted.operation_id.starts_with("arst_"));
    assert_eq!(accepted.operation_id.len(), 69);
    assert_ne!(
        accepted.operation_id,
        restart_operation_id(&claim("other-restart-key", 1))
    );
    let row = encode_acceptance(&first, &accepted).unwrap();
    assert_eq!(row.get_document("_id").unwrap(), &receipt_key(&first));
    assert_eq!(decode(&first, &row).unwrap(), accepted);
    assert_eq!(
        decode(&claim("first-restart-key", 2), &row),
        Err(AgentControlStoreError::Conflict)
    );
    assert!(matches!(
        decode(&claim("other-restart-key", 1), &row),
        Err(AgentControlStoreError::Corrupt(_))
    ));
}

#[test]
fn a_recorded_open_is_the_only_unresolved_effect() {
    let (mut agent, lease, accepted) = restarting();
    let mut row = restart_row(&lease, &accepted);
    let waiting = read_work(&row, &agent).unwrap();
    assert_eq!(waiting.acceptance, accepted);
    assert_eq!(waiting.lease, lease);
    assert!(waiting.dispatched_open.is_none());

    let open = next_open(&agent, 4, Some("kept-conversation"));
    assert!(valid_open(&agent, &accepted, &open));
    for other in [
        next_open(&agent, 5, Some("kept-conversation")),
        next_open(&agent, 4, Some("another")),
        next_open(&agent, 4, None),
    ] {
        assert!(!valid_open(&agent, &accepted, &other));
    }
    let mut changed = open.clone();
    changed.request_sha256 = "0".repeat(64);
    assert!(!valid_open(&agent, &accepted, &changed));

    // A sent Open without its unresolved effect, and the effect without its Open, disagree.
    row.insert(DISPATCH_FIELD, record_bson(&open).unwrap());
    assert!(corrupt(read_work(&row, &agent)));
    let debt = AgentCleanupDebt::open(open.operation_id.clone(), open.request_sha256.clone());
    agent.work.cleanup_debt.push(debt.clone());
    assert_eq!(
        read_work(&row, &agent).unwrap().dispatched_open,
        Some(open.clone())
    );
    let mut unsent = row.clone();
    unsent.remove(DISPATCH_FIELD);
    assert!(corrupt(read_work(&unsent, &agent)));

    let changes: [fn(&mut Agent); 5] = [
        |agent| agent.work.cleanup_debt[0].operation_id.push('x'),
        |agent| agent.work.cleanup_debt[0].request_sha256.push('x'),
        |agent| agent.work.cleanup_debt[0].effect = AgentEffect::CloseProcess,
        |agent| {
            agent
                .work
                .cleanup_debt
                .push(agent.work.cleanup_debt[0].clone())
        },
        |agent| {
            agent.work.receipts.push(AgentWorkReceipt {
                effect: AgentEffect::CloseProcess,
                operation_id: "closed".into(),
                request_sha256: "0".repeat(64),
                completed_at: STOPPED.into(),
            });
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = agent.clone();
        change(&mut other);
        assert!(corrupt(read_work(&row, &other)), "{index}");
    }
    let mut housed = agent.clone();
    housed.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::MaterializeHome,
        operation_id: "home".into(),
        request_sha256: "0".repeat(64),
        completed_at: STOPPED.into(),
    });
    assert!(read_work(&row, &housed).is_ok());
    for field in [ACTIVE_RESTART_FIELD, "op_lease", PREDECESSOR_FIELD] {
        let mut other = row.clone();
        other.remove(field);
        assert!(corrupt(read_work(&other, &agent)), "{field}");
    }
}

#[test]
fn a_teardown_belongs_to_its_restart() {
    let (mut agent, lease, accepted) = restarting();
    let mut row = restart_row(&lease, &accepted);
    let open = next_open(&agent, 4, Some("kept-conversation"));
    row.insert(DISPATCH_FIELD, record_bson(&open).unwrap());
    agent.work.cleanup_debt.push(AgentCleanupDebt::open(
        open.operation_id.clone(),
        open.request_sha256.clone(),
    ));
    assert!(conflict(read_teardown(&row, &agent)));
    let request = ControlRequest::Stop(AgentStopRequest {
        target: AgentControlTarget {
            agent_id: agent.id.clone(),
            worktree_id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            owner: agent.owner.clone(),
            expected_status: AgentStatus::Restarting,
            expected_revision: 8,
        },
        reason: AgentStopReason::Owner,
        requested_at: "2026-01-01T00:02:00Z".into(),
    });
    let operation = ControlOperation::for_owner_request(request.clone()).unwrap();
    row.insert(
        TEARDOWN_FIELD,
        doc! {
            "operation_id": operation.id(),
            "request": record_bson(&request).unwrap(),
            "restart_operation_id": &accepted.operation_id,
            "predecessor": row.get(PREDECESSOR_FIELD).unwrap().clone(),
            "revision": 9_i64,
        },
    );
    // Without the reason on the Agent the request was never scheduled.
    assert!(corrupt(read_teardown(&row, &agent)));
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    assert!(conflict(read_work(&row, &agent)));
    assert!(read_restart_record(&row, &agent).is_ok());
    let (teardown, stored) = read_teardown(&row, &agent).unwrap();
    assert_eq!(teardown.operation_id, operation.id());
    assert_eq!(teardown.acceptance, accepted);
    assert_eq!(teardown.open, open);
    assert!(stored.request == request);

    let changes: [fn(&mut Document); 7] = [
        |stored| drop(stored.insert("restart_operation_id", "other")),
        |stored| drop(stored.insert("revision", 10_i64)),
        |stored| drop(stored.insert("revision", -1_i64)),
        |stored| drop(stored.insert("predecessor", "other")),
        |stored| drop(stored.insert("operation_id", "other")),
        |stored| drop(stored.insert("extra", true)),
        |stored| drop(stored.remove("request")),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = row.clone();
        change(other.get_document_mut(TEARDOWN_FIELD).unwrap());
        assert!(corrupt(read_teardown(&other, &agent)), "{index}");
    }
    let mut other = agent.clone();
    other.owner.0.push('x');
    assert!(corrupt(read_teardown(&row, &other)));
    let mut other = agent.clone();
    other.status = AgentStatus::Stopped;
    assert!(conflict(read_teardown(&row, &other)));
    row.insert(TEARDOWN_FIELD, Bson::Null);
    assert!(corrupt(read_teardown(&row, &agent)));
}

#[test]
fn every_effect_of_the_ledger_keeps_its_meaning() {
    let (mut agent, lease, accepted) = restarting();
    let mut row = restart_row(&lease, &accepted);
    let open = next_open(&agent, 4, Some("kept-conversation"));
    row.insert(DISPATCH_FIELD, record_bson(&open).unwrap());
    agent.work.cleanup_debt.push(AgentCleanupDebt::open(
        open.operation_id.clone(),
        open.request_sha256.clone(),
    ));
    // Whether the effect is the unresolved Open, and whether its receipt belongs to the process.
    for (effect, opens, process) in [
        (AgentEffect::OpenConversation, true, true),
        (AgentEffect::CloseProcess, false, true),
        (AgentEffect::AddWorktree, false, false),
        (AgentEffect::MaterializeHome, false, false),
        (AgentEffect::RemoveHome, false, false),
        (AgentEffect::RemoveWorktree, false, false),
    ] {
        let mut unresolved = agent.clone();
        unresolved.work.cleanup_debt[0].effect = effect;
        assert_eq!(read_work(&row, &unresolved).is_ok(), opens, "{effect:?}");
        let mut completed = agent.clone();
        completed.work.receipts.push(AgentWorkReceipt {
            effect,
            operation_id: "completed".into(),
            request_sha256: "0".repeat(64),
            completed_at: STOPPED.into(),
        });
        assert_eq!(read_work(&row, &completed).is_ok(), !process, "{effect:?}");
    }
}

#[test]
fn a_teardown_keeps_the_reason_of_its_request() {
    let (mut agent, lease, accepted) = restarting();
    let mut row = restart_row(&lease, &accepted);
    let open = next_open(&agent, 4, Some("kept-conversation"));
    row.insert(DISPATCH_FIELD, record_bson(&open).unwrap());
    agent.work.cleanup_debt.push(AgentCleanupDebt::open(
        open.operation_id.clone(),
        open.request_sha256.clone(),
    ));
    let target = AgentControlTarget {
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        expected_status: AgentStatus::Restarting,
        expected_revision: 8,
    };
    let requested_at = "2026-01-01T00:02:00Z".to_owned();
    let reasons = [
        AgentStopReason::Owner,
        AgentStopReason::Operator,
        AgentStopReason::RuntimeLost,
        AgentStopReason::SandboxRetired,
        AgentStopReason::BindingRetired,
        AgentStopReason::Failed,
    ];
    let deleted = ControlRequest::Delete(AgentDeleteRequest {
        target: target.clone(),
        requested_at: requested_at.clone(),
    });
    // A Delete stops the Agent for its owner.
    let mut requests = vec![(deleted, AgentStopReason::Owner)];
    requests.extend(reasons.iter().map(|reason| {
        let stop = ControlRequest::Stop(AgentStopRequest {
            target: target.clone(),
            reason: reason.clone(),
            requested_at: requested_at.clone(),
        });
        (stop, reason.clone())
    }));
    for (request, expected) in requests {
        row.insert(
            TEARDOWN_FIELD,
            doc! {
                "operation_id": format!("ctl_{}", "0".repeat(32)),
                "request": record_bson(&request).unwrap(),
                "restart_operation_id": &accepted.operation_id,
                "predecessor": row.get(PREDECESSOR_FIELD).unwrap().clone(),
                "revision": 9_i64,
            },
        );
        for reason in &reasons {
            agent.requested_stop_reason = Some(reason.clone());
            let read = read_teardown(&row, &agent);
            if *reason == expected {
                let (_, operation) = read.unwrap();
                assert_eq!(operation.id(), format!("ctl_{}", "0".repeat(32)));
                assert!(operation.request == request);
            } else {
                assert!(corrupt(read), "{reason:?}");
            }
        }
    }
}
