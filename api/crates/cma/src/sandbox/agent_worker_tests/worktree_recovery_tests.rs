use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::connection_recovery_cases::settled_agent_fence;
use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
use super::*;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::{Authorization, Caller, Capability};
use layer3_adapter::hosted::HostedMutation;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worktree_recovery_keeps_original_failure_and_completes_same_agent_startup() {
    let (fixture, receiver) = scoped_receiver().await;
    let harness = &fixture.harness;
    let original = harness.admit("worktree-recovery", vec![]).await;
    let operation = fixture.lease(&original.id).await;
    assert_eq!(operation.op_kind, MajorOpKind::StartAgent);
    receiver.refuse(
        ReceiverEffect::Open,
        AdapterError::Rejected(
            "agent_worktree_checkout_retained: worktree addition left partial or mismatched Git state; explicit recovery is required"
                .into(),
        ),
    );
    fixture.run(&fixture.candidate(&original.id).await).await;
    let failed = harness.stored(&original.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_runtime_rejected"
    );
    assert_eq!(failed.work.resolved_skills, Some(vec![]));
    let original_worktree = harness
        .store
        .get_worktree(&failed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = harness
        .store
        .get_workspace(&failed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let debt = layer2_core::sandbox::worktree_add_cleanup_debt(&workspace, &original_worktree);
    assert_eq!(failed.work.cleanup_debt, std::slice::from_ref(&debt));
    let old_logs = harness.store.agent_log(&failed.id, 0, 100).await.unwrap();
    let owner = Caller::new(
        failed.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let next = harness
        .store
        .begin_agent_worktree_recovery(
            &failed.id,
            &owner,
            "awr_explicit",
            &WorktreeId::generate(),
            rfc3339_at(harness.now),
        )
        .await
        .unwrap();
    assert_eq!(next.id, original.id);
    assert_ne!(next.worktree_id, original.worktree_id);
    assert_eq!(
        next.work.worktree_recoveries[0].original_worktree,
        original_worktree
    );
    assert_eq!(
        next.work.worktree_recoveries[0].original_failure,
        *failed.failure.as_ref().unwrap()
    );
    let archived = &next.work.worktree_recoveries[0].original_cleanup_debt;
    assert_eq!(archived.operation_id, debt.operation_id);
    assert_eq!(archived.request_sha256, debt.request_sha256);
    assert_eq!(next.work.resolved_skills, failed.work.resolved_skills);
    let recovery = fixture.lease(&original.id).await;
    assert_eq!(recovery.op_kind, MajorOpKind::StartAgent);
    assert_eq!(recovery.phase, OpExecPhase::Executing);
    assert_ne!(recovery.op_id, operation.op_id);
    assert!(recovery.op_fence > operation.op_fence);
    fixture.run(&fixture.candidate(&original.id).await).await;
    let ready = harness.stored(&original.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.conversation.conversation_id.is_some());
    assert_eq!(
        ready.work.worktree_recoveries,
        next.work.worktree_recoveries
    );
    let retained = harness
        .store
        .get_worktree(&original.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, WorktreeStatus::Failed);
    assert_eq!(retained.path, original_worktree.path);
    assert_eq!(retained.branch, original_worktree.branch);
    let logs = harness.store.agent_log(&ready.id, 0, 100).await.unwrap();
    assert_eq!(&logs[..old_logs.len()], &old_logs);
    let requests = receiver.mutations();
    let additions = requests
        .iter()
        .filter_map(|request| match request {
            HostedMutation::OpenComplete(value) => {
                Some(value.request.resources.worktree.name.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(additions, ["wt-1", "wt-2"]);
    assert!(!requests
        .iter()
        .any(|request| matches!(request, HostedMutation::PurgeSlot(_))));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_checkout_refusal_survives_deadline_and_preserves_the_original_command() {
    for segmented in [false, true] {
        Box::pin(recover_after_lost_checkout_refusal(segmented, false)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn replacement_checkout_deadline_preserves_predecessor_and_settles_original_command() {
    for segmented in [false, true] {
        Box::pin(recover_after_lost_checkout_refusal(segmented, true)).await;
    }
}

async fn recover_after_lost_checkout_refusal(segmented: bool, replacement_expires: bool) {
    use super::startup_failure_tests::pending_startup_command;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::store::skill_result_test_support::assert_format;
    use mongodb::bson::{doc, Document};

    let (fixture, receiver) = scoped_receiver().await;
    let harness = &fixture.harness;
    let (original, command_id) = pending_startup_command(&fixture, "lost-checkout-refusal").await;
    if segmented {
        let admitted = fixture.row(&original.id).await;
        harness
            .store
            .install_segmented_control_fixture(&original)
            .await;
        // This format fixture recreates the Agent record. Restore the exact
        // admission fields it omits, including the original pending command.
        let fields: Document = [
            "op_lease",
            "admission_first_input",
            "startup_first_input",
            "startup_command",
            "startup_command_hold",
            "startup_command_origin",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), admitted.get(key).unwrap().clone()))
        .collect();
        let update = fixture
            .database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": original.id.as_str(), "document_schema_version": 2_i64},
                doc! {"$set": fields},
            )
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
    }
    assert_format(&harness.store, &original.id, segmented).await;
    let before_open = harness.store.agent_log(&original.id, 0, 100).await.unwrap();
    receiver.refuse(
        ReceiverEffect::Open,
        AdapterError::Unavailable("lost Open reply".into()),
    );
    fixture.run(&fixture.candidate(&original.id).await).await;

    let current = harness.stored(&original.id).await;
    assert_eq!(current.status, AgentStatus::Starting);
    let row = fixture.row(&original.id).await;
    assert!(!row.contains_key("startup_worktree_refusal"));
    let calls = receiver.mutations();
    let [HostedMutation::OpenComplete(open)] = calls.as_slice() else {
        panic!("expected only an Open before the deadline");
    };
    let open_digest = layer2_core::profiles::content_digest(&open.request).unwrap();
    let detail = "original staged checkout has uncertain Git state";
    receiver.refuse(
        ReceiverEffect::Purge,
        AdapterError::Rejected(format!(
            "agent_purge_checkout_retained: {}: {detail}",
            open.request.rt_op_id
        )),
    );

    expire_checkout_attempt(&fixture, &original.id).await;
    fixture.run(&fixture.candidate(&original.id).await).await;

    let failed = harness.stored(&original.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    let failure = failed.failure.as_ref().unwrap();
    assert_eq!(failure.class, "agent_runtime_rejected");
    assert_eq!(
        failure.detail,
        format!("agent_worktree_checkout_retained: {detail}")
    );
    let worktree = harness
        .store
        .get_worktree(&failed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = harness
        .store
        .get_workspace(&failed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Failed);
    assert_eq!(
        failed.work.cleanup_debt,
        [layer2_core::sandbox::worktree_add_cleanup_debt(
            &workspace, &worktree
        )]
    );
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Purge), 1);
    let row = fixture.row(&original.id).await;
    let receipt = row.get_document("startup_failure_receipt").unwrap();
    assert_eq!(receipt.get_str("rollback_cause").unwrap(), "deadline");
    let reservation = receipt.get_document("reservation").unwrap();
    assert_eq!(
        reservation.get_str("open_payload_sha256").unwrap(),
        open_digest
    );
    let refusal = reservation
        .get_document("startup_worktree_refusal")
        .unwrap();
    assert_eq!(
        refusal.get_str("effect_key").unwrap(),
        open.request.rt_op_id
    );
    assert_eq!(refusal.get_str("detail").unwrap(), detail);
    let commands = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"_id": command_id.as_str(), "agent_id": original.id.as_str()};
    let before = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.get_str("status").unwrap(), "pending_startup");
    let retained_binding = before.get_document("startup_operation").unwrap();

    let owner = Caller::new(
        failed.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let replacement = harness
        .store
        .begin_agent_worktree_recovery(
            &failed.id,
            &owner,
            "awr_lost_reply",
            &WorktreeId::generate(),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    if replacement_expires {
        expire_checkout_attempt(&fixture, &original.id).await;
        assert_eq!(
            fixture.run(&fixture.candidate(&original.id).await).await,
            ScheduleOutcome::Completed
        );
        let terminal = harness.stored(&original.id).await;
        assert_eq!(terminal.status, AgentStatus::Failed);
        assert_eq!(
            terminal.failure.as_ref().unwrap().class,
            "agent_startup_deadline"
        );
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        assert_eq!(receiver.count(ReceiverEffect::Purge), 2);
        let calls = receiver.mutations();
        let Some(HostedMutation::PurgeSlot(purge)) = calls.last() else {
            panic!("replacement rollback must call fenced Purge");
        };
        assert_eq!(purge.request.worktree.as_ref().unwrap().name, "wt-2");
        let original_tree = harness
            .store
            .get_worktree(&failed.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(original_tree.status, WorktreeStatus::Failed);
        assert_eq!(original_tree.branch, worktree.branch);
        assert_eq!(
            terminal.work.worktree_recoveries,
            replacement.work.worktree_recoveries
        );
        assert_eq!(
            terminal.work.worktree_recoveries[0].original_failure,
            *failure
        );
        let new_tree = harness
            .store
            .get_worktree(&replacement.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(new_tree.status, WorktreeStatus::Removed);
        let command = commands.find_one(command_filter).await.unwrap().unwrap();
        assert_eq!(command.get_str("status").unwrap(), "failed");
        assert_eq!(
            command.get_document("startup_operation").unwrap(),
            retained_binding
        );
        let fence = settled_agent_fence(&fixture, &terminal.id).await;
        assert_eq!(
            command.get_i64("startup_failure_fence").unwrap(),
            i64::try_from(fence).unwrap()
        );
        assert_format(&harness.store, &original.id, segmented).await;
        fixture.database.drop().await.unwrap();
        return;
    }
    fixture.run(&fixture.candidate(&original.id).await).await;
    let ready = harness.stored(&original.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_format(&harness.store, &original.id, segmented).await;
    let final_log = harness.store.agent_log(&original.id, 0, 100).await.unwrap();
    assert_eq!(&final_log[..before_open.len()], &before_open);
    assert_eq!(ready.work.worktree_recoveries[0].original_failure, *failure);
    let command = commands.find_one(command_filter).await.unwrap().unwrap();
    assert_ne!(command.get_str("status").unwrap(), "pending_startup");
    assert_eq!(
        command.get_document("startup_operation").unwrap(),
        retained_binding
    );
    let recovered_fence = settled_agent_fence(&fixture, &ready.id).await;
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        i64::try_from(recovered_fence).unwrap()
    );
    fixture.database.drop().await.unwrap();
}

async fn expire_checkout_attempt(fixture: &ScopedDeleteFixture, id: &AgentId) {
    use mongodb::bson::{doc, DateTime, Document};

    let lease = fixture.lease(id).await;
    let expired = DateTime::now().timestamp_millis() - 1;
    let due = layer2_core::now_rfc3339();
    let update = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": id.as_str(), "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap()},
            doc! {"$set": {
                "op_lease.lease_until_ms": expired, "op_lease.deadline_at_ms": expired,
                "work_ready_at": &due, "record.work.ready_at": &due,
            }},
        )
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn published_agent_stop_does_not_wait_for_old_connection_lease_and_fences_old_publication() {
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::store::AgentStopRequest;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("stop-published-lease", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    fixture.run(&candidate).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let original_fence = settled_agent_fence(&fixture, &agent.id).await;
    let owner = fixture
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let witness = harness
        .store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .expect("Ready attachment witness before Stop");
    assert_eq!(witness.attachment.authority_fence, original_fence);

    let stopping = harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::BindingRetired,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(stopping.status, AgentStatus::Stopping);
    assert!(stopping.work.cleanup_not_before.is_none());
    let stop = fixture.lease(&agent.id).await;
    assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
    assert!(stop.op_fence > original_fence);
    assert!(harness
        .store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .is_none());

    fixture.run(&candidate).await;
    let terminal = harness.stored(&agent.id).await;
    assert_eq!(terminal.status, AgentStatus::Stopped);
    assert_eq!(terminal.stop_reason, Some(AgentStopReason::BindingRetired));
    assert_eq!(
        terminal.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(terminal.worktree_id, ready.worktree_id);
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .homes
        .contains_key(&AgentSlot::new(agent.id.to_string())));
    fixture.database.drop().await.unwrap();
}
