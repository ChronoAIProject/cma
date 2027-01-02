//! Scoped Stop retry and scheduling on an adopted log.
use super::*;
use crate::store::sandbox_mongo_integration_tests::agent_transaction_tests::capacity_tests::mongo::ScopedControl;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::{lifecycle::MajorOpKind, store::*, *};
use mongodb::bson::{Bson, Document};
use std::time::{Duration, SystemTime};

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

async fn unknown(admin: &mongodb::Client, app: &str, mode: Bson) -> Document {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": mode,
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": app,
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "injected uncertainty"
                }
            }
        })
        .await
        .unwrap()
}

async fn clear(admin: &mongodb::Client) -> Document {
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap()
}

fn attempts(response: &Document) -> i64 {
    response
        .get_i64("count")
        .or_else(|_| response.get_i32("count").map(i64::from))
        .expect("commit failpoint counter")
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn worker_root_settles_segmented_publication_and_aborts_later_domain_refusal() {
    let mut f = fixture(2).await;
    hierarchy(&f).await;
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&f.agent),
        reason: AgentStopReason::Owner,
        requested_at: layer2_core::now_rfc3339(),
    };
    assert!(matches!(
        f.store.schedule_agent_stop(request).await.unwrap(),
        AgentControlResult::Scheduled(_)
    ));
    let control = ScopedControl::new(&f.agent);
    let (current, _, _, _, lease) = control.claim(&f.store, SystemTime::now()).await;
    assert_eq!(current.status, AgentStatus::Stopping);
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    let before = collection(&f.store, PUBLICATIONS)
        .count_documents(doc! {})
        .await
        .unwrap();
    let log_len = current.conversation.last_seq;
    let tail = f
        .store
        .agent_log_entry(&current.id, log_len)
        .await
        .unwrap()
        .unwrap();
    // A retry cannot publish against a substituted aggregate or a different tail.
    let mut wrong_tail = tail.clone();
    wrong_tail.seq -= 1;
    let failure_class = "agent_runtime_unavailable";
    let delay = Duration::from_secs(1);
    let mut altered = current.clone();
    altered.title = Some("foreign domain change".into());
    assert_eq!(
        control
            .authority
            .run(f.store.retry_scoped_agent_control(
                &altered,
                &lease,
                Some(&tail),
                failure_class,
                delay,
            ))
            .await
            .unwrap()
            .unwrap(),
        TransitionOutcome::Superseded
    );
    assert_eq!(
        control
            .authority
            .run(f.store.retry_scoped_agent_control(
                &current,
                &lease,
                Some(&wrong_tail),
                failure_class,
                delay,
            ))
            .await
            .unwrap(),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        f.store.get_agent(&current.id).await.unwrap().as_ref(),
        Some(&current)
    );
    assert_eq!(
        f.store.agent_log.count_documents(doc! {}).await.unwrap(),
        log_len
    );
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        before
    );

    let (admin, app) = keyed_restart::isolated(&mut f).await;
    let armed = unknown(&admin, &app, Bson::String("alwaysOn".into())).await;
    let result = control
        .authority
        .run(f.store.retry_scoped_agent_control(
            &current,
            &lease,
            Some(&tail),
            failure_class,
            delay,
        ))
        .await;
    let disarmed = clear(&admin).await;
    // Every attempted commit receives an uncertain reply until the caller returns.
    assert!(attempts(&disarmed) - attempts(&armed) >= 5);
    assert_eq!(result.unwrap().unwrap(), TransitionOutcome::Applied);

    let saved = f.store.get_agent(&current.id).await.unwrap().unwrap();
    assert_eq!(saved.operation_lease(), Some(&lease));
    assert_eq!(current.work.attempts, 0);
    assert_eq!(
        layer2_core::seconds_from_rfc3339(&saved.work.ready_at),
        Some(layer2_core::seconds_from_rfc3339(&saved.updated_at).unwrap() + 1)
    );
    let mut expected = current.clone();
    expected.revision += 1;
    expected.work.attempts += 1;
    expected.conversation.last_seq += 1;
    expected.updated_at = saved.updated_at.clone();
    expected.work.ready_at = saved.work.ready_at.clone();
    assert_eq!(saved, expected);
    assert_eq!(
        f.store.agent_log.count_documents(doc! {}).await.unwrap(),
        log_len + 1
    );
    assert_eq!(
        f.store.agent_log_entry(&current.id, log_len).await.unwrap(),
        Some(tail)
    );
    let retry = f
        .store
        .agent_log_entry(&current.id, log_len + 1)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        retry.kind,
        AgentLogKind::ControlOperationFailed {
            op_kind: MajorOpKind::StopAgent,
            op_id,
            originating_fence,
            failure,
        } if op_id == lease.op_id
            && originating_fence == lease.originating_fence()
            && failure.class == failure_class
    ));
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        before + 1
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
    unknown(&admin, &app, Bson::Document(doc! { "times": 5_i32 })).await;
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
