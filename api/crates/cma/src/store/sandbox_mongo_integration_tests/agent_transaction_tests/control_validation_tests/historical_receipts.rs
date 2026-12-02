use super::*;

#[test]
fn historical_owner_stop_is_separate_from_the_replacement_stop() {
    use layer3_adapter::{AgentCloseRequest, AgentProcessAction, AgentSlot};

    let mut original = agent_for_worker("agt_restart_stop_predecessor", NOW);
    original.conversation.conversation_id = Some("retained-conversation".into());
    original.conversation.runtime_generation = Some(1);
    let first_stop = ControlOperation::restore(
        ControlRequest::Stop(AgentStopRequest {
            target: AgentControlTarget::from(&original),
            reason: AgentStopReason::Owner,
            requested_at: NOW.into(),
        }),
        format!("ctl_{}", "a".repeat(64)),
    )
    .unwrap();
    let old_scheduled = numbered_admission(&first_stop, &original);
    let old_receipt = first_stop.receipt_update(&old_scheduled).unwrap();
    let mut replacement = original;
    replacement.revision = old_scheduled.revision + 4;
    replacement.work.settle(MINUTE.into());
    replacement.status = AgentStatus::Starting;
    let close = AgentCloseRequest::new(
        AgentProcessAction::Close.operation_id(replacement.id.as_str(), 1),
        AgentSlot::new(replacement.id.as_str()),
    );
    let field = "control_restart_predecessor_v1";
    let mut document = doc! {
        (field): {
            "restart_revision": replacement.revision as i64,
            "conversation_id": "retained-conversation",
            "provision_generation": 1_i64,
            "closed_incarnation": 1_i64,
            "restart_incarnation": 2_i64,
            "close_operation_id": &close.operation_id,
            "close_request_sha256": &close.request_sha256,
            "stop": old_receipt.get_document(STOP_RECEIPT_FIELD).unwrap(),
        },
    };
    let decoded = read_control_receipts(&document, &replacement).unwrap();
    assert!(!first_stop.was_recorded(&decoded, &old_scheduled));

    replacement.status = AgentStatus::Ready;
    replacement.revision += 1;
    replacement.conversation.runtime_generation = Some(2);
    let second_stop = ControlOperation::for_owner_request(ControlRequest::Stop(AgentStopRequest {
        target: AgentControlTarget::from(&replacement),
        reason: AgentStopReason::Owner,
        requested_at: MINUTE.into(),
    }))
    .unwrap();
    let new_scheduled = numbered_admission(&second_stop, &replacement);
    document.extend(second_stop.receipt_update(&new_scheduled).unwrap());
    let decoded = read_control_receipts(&document, &new_scheduled).unwrap();
    assert!(second_stop.was_recorded(&decoded, &new_scheduled));
    assert!(!first_stop.was_recorded(&decoded, &old_scheduled));

    let mut stale = document.clone();
    stale.extend(old_receipt.clone());
    assert!(matches!(
        read_control_receipts(&stale, &new_scheduled),
        Err(AgentControlStoreError::Corrupt(_))
    ));
    let mut wrong_close = document.clone();
    wrong_close
        .get_document_mut(field)
        .unwrap()
        .insert("close_request_sha256", "0".repeat(64));
    assert!(matches!(
        read_control_receipts(&wrong_close, &new_scheduled),
        Err(AgentControlStoreError::Corrupt(_))
    ));
    let mut wrong_owner = document.clone();
    let request = wrong_owner
        .get_document_mut(field)
        .unwrap()
        .get_document_mut("stop")
        .unwrap()
        .get_document_mut("request")
        .unwrap()
        .get_document_mut("request")
        .unwrap();
    request
        .get_document_mut("target")
        .unwrap()
        .insert("owner", "other-owner");
    assert!(matches!(
        read_control_receipts(&wrong_owner, &new_scheduled),
        Err(AgentControlStoreError::Corrupt(_))
    ));
}

pub(super) fn numbered_admission(operation: &ControlOperation, current: &Agent) -> Agent {
    use crate::store::agent_control_transaction::stop::seal_conversation;
    let (kind, reason, at) = match &operation.request {
        ControlRequest::Stop(request) => (
            MajorOpKind::StopAgent,
            Some(&request.reason),
            &request.requested_at,
        ),
        ControlRequest::Delete(request) => (MajorOpKind::DeleteAgent, None, &request.requested_at),
    };
    let millis = i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1000;
    // The production admission advances the retained high-water fence even when the predecessor has settled.
    let mut lease = ActiveOpLease::successor(
        current.operation_lease(),
        operation.id().into(),
        kind,
        "unclaimed".into(),
        millis,
    )
    .unwrap();
    lease.op_fence = current.operation_fence().checked_add(1).unwrap();
    lease.lease_until_ms = 0;
    let (next, _) = seal_conversation(current, reason, at, &lease)
        .unwrap_or_else(|_| panic!("numbered control admission fixture was rejected"));
    next
}

pub(super) async fn guarded_control_matrix() {
    use layer2_core::sandbox::lifecycle::{
        admit, AdmissionDecision, AdmissionRequest, AdmissionState,
    };

    let (client, name) = database("control_admission_matrix").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, _, current) = claimed_agent_work_fixture(&store, "control_matrix").await;
    let state = AdmissionState::new(parent.status);
    assert_eq!(
        admit(state, AdmissionRequest::StopAgent(current.status)),
        AdmissionDecision::Preempt
    );
    let stop = AgentStopRequest {
        target: AgentControlTarget::from(&current),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let scheduled = match store.schedule_agent_stop(stop.clone()).await.unwrap() {
        AgentControlResult::Scheduled(agent) => agent,
        AgentControlResult::Existing(_) => panic!("new stop must be scheduled"),
    };
    assert_eq!(scheduled.status, AgentStatus::Stopping);
    assert!(scheduled.operation_fence() > current.operation_fence());
    assert_eq!(
        store.schedule_agent_stop(stop.clone()).await.unwrap(),
        AgentControlResult::Existing(scheduled.clone())
    );
    let mut changed = stop;
    changed.reason = AgentStopReason::Operator;
    assert_eq!(
        store.schedule_agent_stop(changed).await,
        Err(AgentControlStoreError::StopReasonConflict)
    );
    assert_eq!(
        store.get_agent(&scheduled.id).await.unwrap(),
        Some(scheduled.clone())
    );

    let stopped =
        super::super::control_snapshot_tests::settle_stopped_snapshot(&store, &scheduled).await;
    let stopped_request = AgentStopRequest {
        target: AgentControlTarget::from(&stopped),
        reason: AgentStopReason::Owner,
        requested_at: MINUTE.into(),
    };
    assert_eq!(
        admit(
            AdmissionState::new(parent.status),
            AdmissionRequest::StopAgent(stopped.status)
        ),
        AdmissionDecision::Idempotent
    );
    assert_eq!(
        store.schedule_agent_stop(stopped_request).await.unwrap(),
        AgentControlResult::Existing(stopped.clone())
    );

    let delete = AgentDeleteRequest {
        target: AgentControlTarget::from(&stopped),
        requested_at: MINUTE.into(),
    };
    assert_eq!(
        admit(
            AdmissionState::new(parent.status),
            AdmissionRequest::DeleteAgent(stopped.status)
        ),
        AdmissionDecision::Admit
    );
    let deleting = match store.schedule_agent_delete(delete.clone()).await.unwrap() {
        AgentControlResult::Scheduled(agent) => agent,
        AgentControlResult::Existing(_) => panic!("new delete must be scheduled"),
    };
    assert!(deleting.operation_fence() > stopped.operation_fence());
    assert_eq!(
        store.schedule_agent_delete(delete).await.unwrap(),
        AgentControlResult::Existing(deleting.clone())
    );
    assert_eq!(store.get_agent(&deleting.id).await.unwrap(), Some(deleting));
    client.database(&name).drop().await.unwrap();
}
