use cma_core_store::agent_control_receipt::{
    read_control_receipts, receipts_belong_to_agent, ControlOperation, ControlReceipt,
    ControlRequest, DELETE_RECEIPT_FIELD, STOP_RECEIPT_FIELD,
};
use layer2_core::sandbox::{
    lifecycle::SandboxStatus,
    store::{AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentStopRequest},
    Agent, AgentStatus, AgentStopReason, TypedFailure,
};
use mongodb::bson::{doc, Bson, Document};

const NOW: &str = "2026-09-05T00:30:01Z";

fn stop_of(agent: &Agent, reason: AgentStopReason) -> ControlRequest {
    ControlRequest::Stop(AgentStopRequest {
        target: AgentControlTarget::from(agent),
        reason,
        requested_at: NOW.into(),
    })
}

fn delete_of(agent: &Agent) -> ControlRequest {
    ControlRequest::Delete(AgentDeleteRequest {
        target: AgentControlTarget::from(agent),
        requested_at: NOW.into(),
    })
}

fn operation(request: ControlRequest, digit: &str) -> ControlOperation {
    ControlOperation::restore(request, format!("ctl_{}", digit.repeat(32)))
        .unwrap_or_else(|error| panic!("{error:?}"))
}

/// A ready Agent, the same Agent with its Stop scheduled, and the stored Stop.
fn stopping() -> (Agent, Agent, Document) {
    let ready = super::retained_decisions::agent();
    let mut agent = ready.clone();
    agent.status = AgentStatus::Stopping;
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    agent.revision += 1;
    let row = operation(stop_of(&ready, AgentStopReason::Owner), "a")
        .receipt_update(&agent)
        .unwrap();
    (ready, agent, row)
}

/// The stopped Agent of that Stop with its Delete scheduled, and both receipts.
fn deleting() -> (Agent, Agent, Document) {
    let (_, mut stopped, mut row) = stopping();
    stopped.status = AgentStatus::Stopped;
    stopped.requested_stop_reason = None;
    stopped.stop_reason = Some(AgentStopReason::Owner);
    stopped.stopped_at = Some(NOW.into());
    stopped.revision += 1;
    let mut agent = stopped.clone();
    agent.status = AgentStatus::Deleting;
    agent.revision += 1;
    row.extend(
        operation(delete_of(&stopped), "b")
            .receipt_update(&agent)
            .unwrap(),
    );
    (stopped, agent, row)
}

fn read(row: &Document, agent: &Agent) -> Result<(bool, bool), String> {
    match read_control_receipts(row, agent, |_, _| Ok(())) {
        Ok(receipts) => Ok((receipts.stop.is_some(), receipts.delete.is_some())),
        Err(AgentControlStoreError::Corrupt(detail)) => Err(detail),
        Err(error) => panic!("{error:?}"),
    }
}

fn changed(row: &Document, field: &str, key: &str, value: impl Into<Bson>) -> Document {
    let mut row = row.clone();
    row.get_document_mut(field).unwrap().insert(key, value);
    row
}

#[test]
fn an_operation_keeps_its_exact_id() {
    let agent = super::retained_decisions::agent();
    let id = |request| {
        ControlOperation::for_owner_request(request)
            .unwrap_or_else(|error| panic!("{error:?}"))
            .id()
            .to_owned()
    };
    let owner = id(stop_of(&agent, AgentStopReason::Owner));
    assert_eq!(owner.len(), 36);
    assert_eq!(owner, id(stop_of(&agent, AgentStopReason::Owner)));
    assert_ne!(owner, id(stop_of(&agent, AgentStopReason::Operator)));
    assert_ne!(owner, id(delete_of(&agent)));
    let mut later = agent.clone();
    later.revision += 1;
    assert_ne!(owner, id(stop_of(&later, AgentStopReason::Owner)));

    let restored = |id: String| ControlOperation::restore(delete_of(&agent), id).is_ok();
    for digits in [32, 64] {
        assert!(restored(format!("ctl_{}", "f".repeat(digits))));
    }
    for id in [
        format!("ctl_{}", "g".repeat(32)),
        format!("ctl_{}", "A".repeat(32)),
        format!("ctl_{}", "a".repeat(33)),
        format!("ctl-{}", "a".repeat(32)),
        String::new(),
    ] {
        assert!(!restored(id.clone()), "{id}");
    }
}

#[test]
fn a_stored_receipt_keeps_its_exact_form() {
    let (ready, agent, row) = stopping();
    let request = |target_revision: i64, status: &str| {
        doc! {
            "agent_id": ready.id.as_str(), "worktree_id": ready.worktree_id.as_str(),
            "workspace_id": ready.workspace_id.as_str(), "sandbox_id": ready.sandbox_id.as_str(),
            "owner": ready.owner.as_str(), "expected_status": status,
            "expected_revision": target_revision,
        }
    };
    assert_eq!(
        row,
        doc! {STOP_RECEIPT_FIELD: {
            "document_schema_version": 1_i64,
            "operation_id": format!("ctl_{}", "a".repeat(32)),
            "scheduled_revision": 6_i64,
            "request": {"kind": "stop", "request": {
                "target": request(5, "ready"), "reason": "owner", "requested_at": NOW,
            }},
        }}
    );
    assert_eq!(read(&row, &agent), Ok((true, false)));
    assert_eq!(read(&doc! {}, &agent), Ok((false, false)));

    let inconsistent = Err("stored control_stop_receipt is inconsistent".to_owned());
    for (key, value) in [
        ("document_schema_version", Bson::Int64(2)),
        ("operation_id", Bson::from("ctl_short")),
        ("scheduled_revision", Bson::Int64(7)),
    ] {
        let row = changed(&row, STOP_RECEIPT_FIELD, key, value);
        assert_eq!(read(&row, &agent), inconsistent, "{key}");
    }
    let stop = row.get(STOP_RECEIPT_FIELD).unwrap().clone();
    let moved = doc! {DELETE_RECEIPT_FIELD: stop};
    assert_eq!(
        read(&moved, &agent),
        Err("stored control_delete_receipt is inconsistent".to_owned())
    );
    let unknown = changed(&row, STOP_RECEIPT_FIELD, "extra", true);
    assert!(read(&unknown, &agent)
        .unwrap_err()
        .starts_with("stored control_stop_receipt is invalid: "));
    let null = doc! {STOP_RECEIPT_FIELD: Bson::Null};
    assert!(read(&null, &agent).is_err());

    let mut largest = agent;
    largest.revision = u64::MAX;
    assert!(matches!(
        operation(stop_of(&ready, AgentStopReason::Owner), "a").receipt_update(&largest),
        Err(AgentControlStoreError::Conflict)
    ));
}

#[test]
fn a_receipt_follows_the_workflow_of_its_agent() {
    let (_, agent, row) = stopping();
    let refused =
        Err("stored agent control receipt disagrees with the current workflow".to_owned());
    let mut other = agent.clone();
    other.requested_stop_reason = Some(AgentStopReason::Operator);
    assert_eq!(read(&row, &other), refused);
    let mut ready = agent.clone();
    ready.status = AgentStatus::Ready;
    ready.requested_stop_reason = None;
    assert_eq!(read(&row, &ready), refused);

    let (_, agent, row) = deleting();
    assert_eq!(read(&row, &agent), Ok((true, true)));
    let mut deleted = agent.clone();
    deleted.status = AgentStatus::Deleted;
    assert_eq!(read(&row, &deleted), refused);
    deleted.deleted_at = Some(NOW.into());
    assert_eq!(read(&row, &deleted), Ok((true, true)));

    // The caller's restart check runs before the receipts are compared with the Agent.
    let asked = read_control_receipts(&row, &ready, |stop, delete| {
        assert!(stop.is_some() && delete.is_some());
        Err(AgentControlStoreError::Conflict)
    });
    assert!(matches!(asked, Err(AgentControlStoreError::Conflict)));

    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Retiring;
    let owner = stop_of(&agent, AgentStopReason::Owner);
    assert!(!owner.replays_retirement_stop(&agent, &sandbox));
    assert!(!delete_of(&agent).replays_retirement_stop(&agent, &sandbox));
}

#[test]
fn a_repeated_delete_keeps_the_stop_outcome() {
    let (stopped, agent, _) = deleting();
    let delete = delete_of(&stopped);
    assert!(delete.durable_replay(&agent, &stopped));
    assert!(!delete.durable_replay(&stopped, &stopped));
    let refuses = |change: fn(&mut Agent)| {
        let mut agent = agent.clone();
        change(&mut agent);
        !delete.durable_replay(&agent, &stopped)
    };
    assert!(refuses(
        |agent| agent.stop_reason = Some(AgentStopReason::Operator)
    ));
    assert!(refuses(|agent| agent.stop_reason = None));
    assert!(refuses(|agent| agent.stopped_at = None));
    assert!(refuses(|agent| {
        agent.failure = Some(TypedFailure {
            class: "agent_runtime_unavailable".into(),
            detail: String::new(),
        });
    }));

    // A Stop needs only its own state.
    let (ready, agent, _) = stopping();
    assert!(stop_of(&ready, AgentStopReason::Owner).durable_replay(&agent, &stopped));
    assert!(!stop_of(&ready, AgentStopReason::Operator).durable_replay(&agent, &stopped));
}

#[test]
fn a_receipt_belongs_to_one_agent() {
    let (_, agent, row) = stopping();
    let receipt = |row: &Document| {
        read_control_receipts(row, &agent, |_, _| Ok(()))
            .ok()
            .and_then(|receipts| receipts.stop)
            .unwrap()
    };
    let stored: ControlReceipt = receipt(&row);
    assert!(receipts_belong_to_agent(Some(&stored), None, &agent));
    let foreign: [fn(&mut Agent); 6] = [
        |agent| agent.id.0 = "agt_other".into(),
        |agent| agent.worktree_id.0 = "wkt_other".into(),
        |agent| agent.workspace_id.0 = "wks_other".into(),
        |agent| agent.sandbox_id.0 = "sbx_other".into(),
        |agent| agent.owner.0 = "other".into(),
        |agent| agent.revision = 5,
    ];
    for change in foreign {
        let mut other = agent.clone();
        change(&mut other);
        assert!(!receipts_belong_to_agent(Some(&stored), None, &other));
        assert!(!receipts_belong_to_agent(None, Some(&stored), &other));
        assert_eq!(
            read(&row, &other),
            Err("stored agent control receipt does not match its agent".to_owned())
        );
    }
}

#[test]
fn every_stored_receipt_names_the_agent() {
    let (stopped, agent, row) = deleting();
    let receipts = read_control_receipts(&row, &agent, |_, _| Ok(()))
        .unwrap_or_else(|error| panic!("{error:?}"));
    let (stop, delete) = (receipts.stop.as_ref(), receipts.delete.as_ref());
    assert!(receipts_belong_to_agent(None, None, &agent));
    assert!(receipts_belong_to_agent(stop, delete, &agent));
    // The Delete is later than the stopped Agent, the Stop is not.
    assert!(receipts_belong_to_agent(stop, None, &stopped));
    assert!(!receipts_belong_to_agent(stop, delete, &stopped));
    assert!(!receipts_belong_to_agent(delete, stop, &stopped));
    for field in [STOP_RECEIPT_FIELD, DELETE_RECEIPT_FIELD] {
        let mut foreign = row.clone();
        foreign
            .get_document_mut(field)
            .and_then(|receipt| receipt.get_document_mut("request"))
            .and_then(|request| request.get_document_mut("request"))
            .and_then(|request| request.get_document_mut("target"))
            .unwrap()
            .insert("owner", "other");
        assert_eq!(
            read(&foreign, &agent),
            Err("stored agent control receipt does not match its agent".to_owned()),
            "{field}"
        );
    }
}

#[test]
fn every_stored_receipt_follows_the_workflow() {
    let (_, agent, row) = deleting();
    assert_eq!(read(&row, &agent), Ok((true, true)));
    let refused =
        Err("stored agent control receipt disagrees with the current workflow".to_owned());
    // Only the Stop names another reason.
    let mut other = agent.clone();
    other.stop_reason = Some(AgentStopReason::Operator);
    assert_eq!(read(&row, &other), refused);
    // Only the Delete has not begun.
    let mut other = agent;
    other.status = AgentStatus::Stopped;
    assert_eq!(read(&row, &other), refused);
}

#[test]
fn a_delete_follows_its_stop() {
    let (_, agent, row) = deleting();
    let refused = Err("stored agent control receipts are out of order".to_owned());
    let same = changed(
        &row,
        DELETE_RECEIPT_FIELD,
        "operation_id",
        format!("ctl_{}", "a".repeat(32)),
    );
    assert_eq!(read(&same, &agent), refused);

    let mut early = row;
    let delete = early.get_document_mut(DELETE_RECEIPT_FIELD).unwrap();
    delete.insert("scheduled_revision", 6_i64);
    delete
        .get_document_mut("request")
        .and_then(|request| request.get_document_mut("request"))
        .and_then(|request| request.get_document_mut("target"))
        .unwrap()
        .insert("expected_revision", 5_i64);
    assert_eq!(read(&early, &agent), refused);
}

#[test]
fn an_operation_is_recorded_once() {
    let (stopped, agent, row) = deleting();
    let receipts = read_control_receipts(&row, &agent, |_, _| Ok(()))
        .unwrap_or_else(|error| panic!("{error:?}"));
    let delete = operation(delete_of(&stopped), "b");
    assert!(delete.was_recorded(&receipts, &agent));
    assert!(!delete.was_recorded(&receipts, &stopped));
    assert!(!operation(delete_of(&stopped), "c").was_recorded(&receipts, &agent));
    assert!(!operation(delete_of(&agent), "b").was_recorded(&receipts, &agent));

    let (_, _, only_stop) = stopping();
    let (_, stopping, _) = stopping();
    let receipts = read_control_receipts(&only_stop, &stopping, |_, _| Ok(()))
        .unwrap_or_else(|error| panic!("{error:?}"));
    assert!(!delete.was_recorded(&receipts, &agent));
}

#[test]
fn control_identity_is_reused_for_exact_revision_and_retains_historical_ids() {
    let target = AgentControlTarget {
        agent_id: layer2_core::AgentId("agent-test".into()),
        worktree_id: layer2_core::WorktreeId("worktree-test".into()),
        workspace_id: layer2_core::WorkspaceId("workspace-test".into()),
        sandbox_id: layer2_core::SandboxId("sandbox-test".into()),
        owner: layer2_core::SubjectId::new("test-owner"),
        expected_status: AgentStatus::Stopped,
        expected_revision: 10,
    };
    let mut delete = AgentDeleteRequest {
        target,
        requested_at: "2026-01-01T00:00:00Z".into(),
    };
    let first =
        ControlOperation::for_owner_request(ControlRequest::Delete(delete.clone())).unwrap();
    delete.requested_at = "2026-01-01T00:00:01Z".into();
    let retried =
        ControlOperation::for_owner_request(ControlRequest::Delete(delete.clone())).unwrap();
    assert_eq!(first.id(), retried.id());
    delete.target.expected_revision += 1;
    let successor =
        ControlOperation::for_owner_request(ControlRequest::Delete(delete.clone())).unwrap();
    assert_ne!(first.id(), successor.id());
    let request = ControlRequest::Delete(delete);
    assert!(ControlOperation::restore(request.clone(), first.id().into()).is_ok());
    let historical_id = format!("ctl_{}", "b".repeat(64));
    assert_eq!(
        ControlOperation::restore(request.clone(), historical_id.clone())
            .unwrap()
            .id(),
        historical_id
    );
    assert!(ControlOperation::restore(request.clone(), format!("ctl_{}", "a".repeat(32))).is_ok());
    assert!(ControlOperation::restore(request, format!("ctl_{}", "g".repeat(64))).is_err());
}
