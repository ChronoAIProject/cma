use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_agent_control_plans_exact_replays_and_conflicts() {
    historical_receipts::guarded_control_matrix().await;
}

#[test]
fn agent_control_receipts_bind_the_exact_invocation_and_request() {
    let current = agent_for_worker("agt_control_receipt", NOW);
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&current),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let operation =
        ControlOperation::for_owner_request(ControlRequest::Stop(request.clone())).unwrap();
    let scheduled = numbered_admission(&operation, &current);
    let receipt = operation.receipt_update(&scheduled).unwrap();
    let stored = read_control_receipts(&receipt, &scheduled).unwrap();
    assert!(operation.was_recorded(&stored, &scheduled));

    let replay =
        ControlOperation::for_owner_request(ControlRequest::Stop(request.clone())).unwrap();
    assert_eq!(replay.id(), operation.id());
    assert_eq!(replay.receipt_update(&scheduled).unwrap(), receipt);
    assert!(replay.was_recorded(&stored, &scheduled));

    // A retained receipt from a different invocation must not prove this admission.
    let historical = ControlOperation::restore(
        ControlRequest::Stop(request),
        format!("ctl_{}", "a".repeat(32)),
    )
    .unwrap();
    let historical_receipt = historical.receipt_update(&scheduled).unwrap();
    let stored_historical = read_control_receipts(&historical_receipt, &scheduled).unwrap();
    assert!(!operation.was_recorded(&stored_historical, &scheduled));
    assert!(historical.was_recorded(&stored_historical, &scheduled));

    let no_receipt = read_control_receipts(&Document::new(), &scheduled).unwrap();
    assert!(!operation.was_recorded(&no_receipt, &scheduled));

    let mut other_agent = scheduled.clone();
    other_agent.id = AgentId("agt_other".into());
    assert!(matches!(
        read_control_receipts(&receipt, &other_agent),
        Err(AgentControlStoreError::Corrupt(_))
    ));
    let mut future_request = match operation.request.clone() {
        ControlRequest::Stop(request) => request,
        ControlRequest::Delete(_) => unreachable!("the fixture is a stop request"),
    };
    future_request.target.expected_revision = scheduled.revision + 5;
    let future =
        ControlOperation::for_owner_request(ControlRequest::Stop(future_request.clone())).unwrap();
    assert_ne!(operation.id(), future.id());
    let mut future_scheduled = scheduled.clone();
    future_scheduled.revision = future_request.target.expected_revision + 1;
    let future_receipt = future.receipt_update(&future_scheduled).unwrap();
    assert!(matches!(
        read_control_receipts(&future_receipt, &scheduled),
        Err(AgentControlStoreError::Corrupt(_))
    ));

    let target_mutations = [
        ("agent_id", Bson::String("agt_other".into())),
        ("worktree_id", Bson::String("wkt_other".into())),
        ("workspace_id", Bson::String("wks_other".into())),
        ("sandbox_id", Bson::String("sbx_other".into())),
        ("owner", Bson::String("other-owner".into())),
        ("expected_status", Bson::String("ready".into())),
        (
            "expected_revision",
            Bson::Int64(i64::try_from(scheduled.revision).unwrap()),
        ),
    ];
    for (field, value) in target_mutations {
        let mut changed = receipt.clone();
        stop_receipt_request_mut(&mut changed)
            .get_document_mut("target")
            .unwrap()
            .insert(field, value);
        assert_receipt_rejected(&changed, &operation, &scheduled);
    }
    for (field, value) in [
        ("reason", Bson::String("operator".into())),
        ("requested_at", Bson::String("2026-09-05T00:00:01Z".into())),
    ] {
        let mut changed = receipt.clone();
        stop_receipt_request_mut(&mut changed).insert(field, value);
        assert_receipt_rejected(&changed, &operation, &scheduled);
    }
    let mut changed_kind = receipt.clone();
    changed_kind
        .get_document_mut(STOP_RECEIPT_FIELD)
        .unwrap()
        .get_document_mut("request")
        .unwrap()
        .insert("kind", "delete");
    assert_receipt_rejected(&changed_kind, &operation, &scheduled);
    let mut changed_wrapper = receipt.clone();
    changed_wrapper
        .get_document_mut(STOP_RECEIPT_FIELD)
        .unwrap()
        .get_document_mut("request")
        .unwrap()
        .insert("unexpected", true);
    assert!(matches!(
        read_control_receipts(&changed_wrapper, &scheduled),
        Err(AgentControlStoreError::Corrupt(_))
    ));

    for (field, value) in [
        ("document_schema_version", Bson::Int64(2)),
        ("operation_id", Bson::String("ctl_not-a-uuid".into())),
        (
            "scheduled_revision",
            Bson::Int64(i64::try_from(scheduled.revision + 1).unwrap()),
        ),
        ("unexpected", Bson::Boolean(true)),
    ] {
        let mut malformed = receipt.clone();
        malformed
            .get_document_mut(STOP_RECEIPT_FIELD)
            .unwrap()
            .insert(field, value);
        assert!(matches!(
            read_control_receipts(&malformed, &scheduled),
            Err(AgentControlStoreError::Corrupt(_))
        ));
    }
}

fn stop_receipt_request_mut(document: &mut Document) -> &mut Document {
    document
        .get_document_mut(STOP_RECEIPT_FIELD)
        .unwrap()
        .get_document_mut("request")
        .unwrap()
        .get_document_mut("request")
        .unwrap()
}

fn assert_receipt_rejected(document: &Document, operation: &ControlOperation, scheduled: &Agent) {
    match read_control_receipts(document, scheduled) {
        Ok(receipts) => assert!(!operation.was_recorded(&receipts, scheduled)),
        Err(AgentControlStoreError::Corrupt(_)) => {}
        Err(error) => panic!("receipt mutation returned an unexpected error: {error}"),
    }
}

fn assert_control_receipts_corrupt(document: &Document, agent: &Agent) {
    assert!(matches!(
        read_control_receipts(document, agent),
        Err(AgentControlStoreError::Corrupt(_))
    ));
}

#[test]
fn agent_control_receipts_reject_impossible_histories() {
    let current = agent_for_worker("agt_control_receipt_history", NOW);
    let stop = ControlOperation::for_owner_request(ControlRequest::Stop(AgentStopRequest {
        target: AgentControlTarget::from(&current),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    }))
    .unwrap();
    let scheduled = numbered_admission(&stop, &current);
    let stop_receipt = stop.receipt_update(&scheduled).unwrap();

    for status in ["stopped", "deleted", "failed"] {
        let mut malformed = stop_receipt.clone();
        stop_receipt_request_mut(&mut malformed)
            .get_document_mut("target")
            .unwrap()
            .insert("expected_status", status);
        assert_control_receipts_corrupt(&malformed, &scheduled);
    }

    let mut cleared_stop_workflow = scheduled.clone();
    cleared_stop_workflow.requested_stop_reason = None;
    cleared_stop_workflow.hydrate_operation_lease(None);
    assert_control_receipts_corrupt(&stop_receipt, &cleared_stop_workflow);

    let mut stopped = scheduled.clone();
    stopped.work.settle(MINUTE.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            MINUTE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    let delete = ControlOperation::for_owner_request(ControlRequest::Delete(AgentDeleteRequest {
        target: AgentControlTarget::from(&stopped),
        requested_at: TWO_MINUTES.into(),
    }))
    .unwrap();
    let deleting = numbered_admission(&delete, &stopped);
    let delete_receipt = delete.receipt_update(&deleting).unwrap();

    // A Paused parent permits removal from live and preemptible child states.
    // Their receipts are valid history but cannot prove the original Stopped request.
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Restarting,
        AgentStatus::Failed,
    ] {
        let mut alternate_request = match delete.request.clone() {
            ControlRequest::Delete(request) => request,
            ControlRequest::Stop(_) => unreachable!("the fixture is a delete request"),
        };
        alternate_request.target.expected_status = status;
        let alternate =
            ControlOperation::for_owner_request(ControlRequest::Delete(alternate_request)).unwrap();
        let alternate_receipt = alternate.receipt_update(&deleting).unwrap();
        let decoded = read_control_receipts(&alternate_receipt, &deleting).unwrap();
        assert!(alternate.was_recorded(&decoded, &deleting));
        assert!(!delete.was_recorded(&decoded, &deleting));
    }

    for status in ["deleting", "deleted", "unknown"] {
        let mut malformed = delete_receipt.clone();
        malformed
            .get_document_mut(DELETE_RECEIPT_FIELD)
            .unwrap()
            .get_document_mut("request")
            .unwrap()
            .get_document_mut("request")
            .unwrap()
            .get_document_mut("target")
            .unwrap()
            .insert("expected_status", status);
        assert_control_receipts_corrupt(&malformed, &deleting);
    }

    let mut history = stop_receipt.clone();
    history.extend(delete_receipt.clone());
    read_control_receipts(&history, &deleting).unwrap();

    let mut out_of_order = history.clone();
    let delete_revision = i64::try_from(deleting.revision).unwrap();
    let stop = out_of_order.get_document_mut(STOP_RECEIPT_FIELD).unwrap();
    stop.insert("scheduled_revision", delete_revision);
    stop.get_document_mut("request")
        .unwrap()
        .get_document_mut("request")
        .unwrap()
        .get_document_mut("target")
        .unwrap()
        .insert("expected_revision", delete_revision - 1);
    assert_control_receipts_corrupt(&out_of_order, &deleting);

    let mut duplicate_operation = history;
    let stop_operation_id = duplicate_operation
        .get_document(STOP_RECEIPT_FIELD)
        .unwrap()
        .get_str("operation_id")
        .unwrap()
        .to_owned();
    duplicate_operation
        .get_document_mut(DELETE_RECEIPT_FIELD)
        .unwrap()
        .insert("operation_id", stop_operation_id);
    assert_control_receipts_corrupt(&duplicate_operation, &deleting);
}

#[test]
fn agent_control_reconciliation_accepts_only_valid_workflow_descendants() {
    let current = agent_for_worker("agt_control_descendant", NOW);
    let stop_request = AgentStopRequest {
        target: AgentControlTarget::from(&current),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let stop = ControlRequest::Stop(stop_request);
    let scheduled = numbered_admission(
        &ControlOperation::for_owner_request(stop.clone()).unwrap(),
        &current,
    );
    assert!(stop.durable_replay(&scheduled, &scheduled));

    let mut stopping = scheduled.clone();
    let admitted_at =
        i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "owner-stop".into(),
        MajorOpKind::StopAgent,
        "worker".into(),
        admitted_at,
    )
    .unwrap();
    let successor = lease
        .take_over("successor".into(), lease.lease_until_ms)
        .unwrap();
    assert_eq!(successor.op_id, lease.op_id);
    assert!(successor.op_fence > lease.op_fence);
    stopping.hydrate_operation_lease(Some(successor));
    stopping.revision += 1;
    assert!(stop.durable_replay(&stopping, &scheduled));

    let mut stopped = scheduled.clone();
    stopped.work.settle(MINUTE.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            MINUTE.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    assert!(stop.durable_replay(&stopped, &scheduled));

    let mut invalid_stop = stopped.clone();
    invalid_stop.status = AgentStatus::Starting;
    invalid_stop.hydrate_operation_lease(ActiveOpLease::successor(
        Some(&lease),
        "start".into(),
        MajorOpKind::StartAgent,
        "worker".into(),
        admitted_at,
    ));
    assert!(!stop.durable_replay(&invalid_stop, &scheduled));

    let delete_request = AgentDeleteRequest {
        target: AgentControlTarget::from(&stopped),
        requested_at: TWO_MINUTES.into(),
    };
    let delete = ControlRequest::Delete(delete_request);
    let deleting = numbered_admission(
        &ControlOperation::for_owner_request(delete.clone()).unwrap(),
        &stopped,
    );
    assert!(stop.durable_replay(&deleting, &scheduled));
    assert!(delete.durable_replay(&deleting, &deleting));

    let mut changed_terminal_status = deleting.clone();
    changed_terminal_status.status = AgentStatus::Failed;
    assert!(!delete.durable_replay(&changed_terminal_status, &deleting));

    let mut changed_terminal_evidence = deleting.clone();
    changed_terminal_evidence.stop_reason = Some(AgentStopReason::Operator);
    assert!(!delete.durable_replay(&changed_terminal_evidence, &deleting));

    let mut deleted = deleting.clone();
    deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    assert!(stop.durable_replay(&deleted, &scheduled));
    assert!(delete.durable_replay(&deleted, &deleting));

    deleted.status = AgentStatus::Stopping;
    deleted.hydrate_operation_lease(Some(lease));
    assert!(!stop.durable_replay(&deleted, &scheduled));
    assert!(!delete.durable_replay(&deleted, &deleting));

    let mut failed = agent_for_worker("agt_control_failed_descendant", NOW);
    failed.work.settle(NOW.into());
    failed
        .fail(
            TypedFailure {
                class: "startup_failed".into(),
                detail: "runtime did not start".into(),
            },
            MINUTE.into(),
        )
        .unwrap();
    let failed_delete = ControlRequest::Delete(AgentDeleteRequest {
        target: AgentControlTarget::from(&failed),
        requested_at: TWO_MINUTES.into(),
    });
    let failed_deleting = numbered_admission(
        &ControlOperation::for_owner_request(failed_delete.clone()).unwrap(),
        &failed,
    );
    assert!(failed_delete.durable_replay(&failed_deleting, &failed_deleting));

    let mut changed_failed_status = failed_deleting.clone();
    changed_failed_status.status = AgentStatus::Stopped;
    assert!(!failed_delete.durable_replay(&changed_failed_status, &failed_deleting));

    let mut failed_deleted = failed_deleting.clone();
    failed_deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    assert!(failed_delete.durable_replay(&failed_deleted, &failed_deleting));

    failed_deleted.failure = None;
    assert!(!failed_delete.durable_replay(&failed_deleted, &failed_deleting));
}

#[test]
fn agent_control_reconciliation_binds_profile_and_origin() {
    let expected = agent_for_worker("agt_control_incarnation", NOW);
    assert!(same_agent_incarnation(&expected, &expected));

    let mut changed_profile = expected.clone();
    changed_profile.profile.digest = "e".repeat(64);
    assert!(!same_agent_incarnation(&changed_profile, &expected));

    let mut changed_origin = expected.clone();
    changed_origin.origin = AgentOrigin::Trigger {
        trigger_id: "trigger-1".into(),
        launch_id: "launch-1".into(),
    };
    assert!(!same_agent_incarnation(&changed_origin, &expected));
}

#[test]
fn agent_control_reconciliation_errors_fail_closed() {
    let commit = mongodb::error::Error::custom("ambiguous commit");
    assert!(matches!(
        reconciliation_error(
            LineageError::Domain(AgentControlStoreError::NotFound),
            &commit,
        ),
        AgentControlStoreError::Unavailable(_)
    ));
    assert!(matches!(
        reconciliation_error(
            LineageError::Domain(AgentControlStoreError::Corrupt("parent mismatch".into())),
            &commit,
        ),
        AgentControlStoreError::Unavailable(_)
    ));
    assert_eq!(
        reconciliation_error(LineageError::ReceiptCorrupt("bad receipt".into()), &commit),
        AgentControlStoreError::Corrupt("bad receipt".into())
    );
}

mod historical_receipts;
use historical_receipts::numbered_admission;

#[test]
fn claimed_delete_receipt_rejects_foreign_key_and_incomplete_journal() {
    use crate::store::agent_control_transaction::delete::claimed_delete_receipt_matches;

    let mut agent = agent_for_worker("agt_claimed_delete_receipt", NOW);
    agent.status = AgentStatus::Deleted;
    agent.deleted_at = Some(NOW.into());
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "startup".into(),
    };
    let lease = ActiveOpLease::successor(
        None,
        "delete-receipt".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    )
    .unwrap();
    let fence = i64::try_from(lease.op_fence).unwrap();
    let revision = i64::try_from(agent.revision).unwrap();
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("purge_agent_slot");
    let mut row = doc! {
        "_id": agent.id.as_str(),
        "owner": agent.owner.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
        "workspace_id": agent.workspace_id.as_str(),
        "worktree_id": agent.worktree_id.as_str(),
        "revision": revision,
        "op_lease": crate::store::sandbox_mongo::record_bson(&lease).unwrap(),
        "agent_settled_operation": {
            "operation_id": lease.op_id.as_str(),
            "op_fence": fence,
            "observation_generation": revision,
        },
        "agent_delete_finality": {
            "authority_fence": fence,
            "receipt": {"slot": agent.id.as_str(), "rt_op_id": key.as_str()},
        },
        "record": {"work": {"receipts": [], "cleanup_debt": []}},
    };
    assert!(claimed_delete_receipt_matches(&row, &agent));
    row.get_document_mut("agent_delete_finality")
        .unwrap()
        .get_document_mut("receipt")
        .unwrap()
        .insert("rt_op_id", "other-purge");
    assert!(!claimed_delete_receipt_matches(&row, &agent));

    row.insert("agent_delete_finality", doc! {"kind": "undispatched"});
    assert!(claimed_delete_receipt_matches(&row, &agent));
    let mut missing = row.clone();
    missing
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("work")
        .unwrap()
        .remove("cleanup_debt");
    assert!(!claimed_delete_receipt_matches(&missing, &agent));
    row.insert("startup_open_payload", Bson::Null);
    assert!(!claimed_delete_receipt_matches(&row, &agent));
}
