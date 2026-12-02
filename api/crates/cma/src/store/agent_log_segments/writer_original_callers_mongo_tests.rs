//! Numbered control roots after adoption, including later domain aborts.
use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{store::*, *};

async fn hierarchy(f: &Fixture) {
    lifecycle_caller::parent(f).await;
    f.store
        .create_worktree(Worktree {
            id: f.agent.worktree_id.clone(),
            workspace_id: f.agent.workspace_id.clone(),
            sandbox_id: f.agent.sandbox_id.clone(),
            owner: f.agent.owner.clone(),
            name: "wt-1".into(),
            path: "/home/cma/receipt/.worktrees/wt-1".into(),
            branch: "cma/wt-1".into(),
            base_commit: "a".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(f.agent.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
}

async fn seed_queued_first_message(f: &mut Fixture) {
    hierarchy(f).await;
    f.agent.conversation.first_message =
        Some(FirstMessageRecord::new("fixture-first-message", "Run the fixture", NOW).unwrap());
    let updated = f
        .store
        .agents
        .update_one(
            doc! {"_id":f.agent.id.as_str()},
            doc! {"$set":agent_replacement_fields(&f.agent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
}

async fn unknown(admin: &mongodb::Client, app: &str) {
    admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand","mode":{"times":5_i32},
        "data":{"failCommands":["commitTransaction"],"appName":app,
        "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected uncertainty"}}
    }).await.unwrap();
}

async fn clear(admin: &mongodb::Client) -> i64 {
    let cleared = admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    cleared
        .get_i64("count")
        .or_else(|_| cleared.get_i32("count").map(i64::from))
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn numbered_stop_appends_and_aborts_on_late_command_refusal() {
    let mut f = fixture(2).await;
    seed_queued_first_message(&mut f).await;
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&f.agent),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    // Stop has staged the Agent and segment publication when it reads its
    // unfinished command lane. A corrupt command must abort that whole write.
    let command_id = doc! {"_id":"fixture-corrupt-command"};
    let mut corrupt = command_id.clone();
    corrupt.extend(doc! {"agent_id":f.agent.id.as_str(), "status":"queued", "agent_order":1_i64});
    f.store.agent_commands.insert_one(&corrupt).await.unwrap();
    assert_eq!(
        f.store
            .schedule_agent_stop(request.clone())
            .await
            .unwrap_err(),
        AgentControlStoreError::Corrupt("command ledger is corrupt".into())
    );
    unchanged(&f).await;
    assert_eq!(
        f.store
            .agent_commands
            .find_one(command_id.clone())
            .await
            .unwrap(),
        Some(corrupt)
    );
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        f.store
            .agent_commands
            .delete_one(command_id)
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let (admin, app) = keyed_restart::isolated(&mut f).await;
    unknown(&admin, &app).await;
    let result = f.store.schedule_agent_stop(request.clone()).await;
    assert!(
        clear(&admin).await >= 5,
        "commit acknowledgement fault must be exercised"
    );
    let AgentControlResult::Scheduled(next) = result.unwrap() else {
        panic!("expected the original numbered Stop result");
    };
    assert_eq!(next.status, AgentStatus::Stopping);
    assert_eq!(next.requested_stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(
        next.operation_lease().unwrap().op_kind,
        MajorOpKind::StopAgent
    );
    assert_eq!(next.revision, f.agent.revision + 1);
    assert_eq!(
        next.conversation.last_seq,
        f.agent.conversation.last_seq + 1
    );
    assert_eq!(
        next.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::Failed
    );
    let AgentControlResult::Existing(replayed) =
        f.store.schedule_agent_stop(request).await.unwrap()
    else {
        panic!("expected Stop replay");
    };
    assert_eq!(replayed, next);
    assert_eq!(f.store.get_agent(&f.agent.id).await.unwrap(), Some(next));
    assert_eq!(
        f.store.agent_log_entry(&f.agent.id, 3).await.unwrap(),
        Some(AgentLogEntry {
            agent_id: f.agent.id.clone(),
            seq: 3,
            appended_at: NOW.into(),
            kind: AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation: 0,
            },
        })
    );
    assert_eq!(f.store.agent_log.count_documents(doc! {}).await.unwrap(), 3);
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    f.destroy().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn control_root_updates_segmented_head_and_exact_original_receipt() {
    let mut f = fixture(2).await;
    hierarchy(&f).await;
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&f.agent),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    };
    let mut foreign = request.clone();
    foreign.target.owner = layer2_core::SubjectId::new("foreign-owner");
    assert!(f.store.schedule_agent_stop(foreign).await.is_err());
    unchanged(&f).await;
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    let (admin, app) = keyed_restart::isolated(&mut f).await;
    unknown(&admin, &app).await;
    let result = f.store.schedule_agent_stop(request.clone()).await;
    clear(&admin).await;
    let AgentControlResult::Scheduled(next) = result.unwrap() else {
        panic!("scheduled control")
    };
    assert_eq!(next.requested_stop_reason, Some(AgentStopReason::Owner));
    assert!(matches!(
        f.store.schedule_agent_stop(request).await.unwrap(),
        AgentControlResult::Existing(_)
    ));
    assert_eq!(f.store.agent_log.count_documents(doc! {}).await.unwrap(), 2);
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        collection(&f.store, HEADS)
            .find_one(doc! {"_id":f.agent.id.as_str()})
            .await
            .unwrap()
            .unwrap()
            .get_i64("revision")
            .unwrap(),
        2
    );
    f.destroy().await;
}
