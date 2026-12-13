use super::publication_tests::prepare_startup_ready;
use super::*;
use crate::store::agent_worker_reconcile::reconcile_publication;
use crate::store::agent_worker_transaction::PublicationReceipt;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::AgentStartupPublication;
use layer2_core::sandbox::{AgentCleanupDebt, AgentWorkLease, SandboxSignInState};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn startup_sign_in_notice_and_completion_are_atomic_with_parent_state() {
    let (client, name) = database("agent_startup_sign_in").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut claim = claim_startup_fixture(&store, "sign_in").await;
    let mut parent = claim.sandbox.clone();
    let expected = parent.revision;
    parent.profile.content.model_access = ModelAccess::OwnCredentials;
    parent.credential.sign_in = SandboxSignInState::Complete;
    parent.revision += 1;
    store.save_sandbox(expected, parent.clone()).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let mut current = claim.agent.clone();
    let proof = prepare_startup_ready(&store, &claim, "conversation-sign-in").await;
    // The retained generic publisher compares the work lease as well as the numbered fence.
    assert_eq!(current.work.next_fence, claim.lease.op_fence);
    current.work.lease = Some(AgentWorkLease {
        holder: claim.lease.owner_member.clone(),
        fence: claim.lease.op_fence,
        expires_at: mongodb::bson::DateTime::from_millis(claim.lease.lease_until_ms)
            .try_to_rfc3339_string()
            .unwrap(),
    });
    current.work.next_fence += 1;
    current.work.resolved_skills = Some(vec![]);
    current.work.cleanup_debt.push(AgentCleanupDebt::open(
        proof.effect_key.clone(),
        proof.open_request_sha256.clone(),
    ));
    replace_agent_fixture(&store, &current).await;
    let mut next = current.clone();
    next.revision += 1;
    next.updated_at.clone_from(&at);
    next.conversation.last_seq += 1;
    let notice = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: claim.lease.owner_member.clone(),
        fence: claim.lease.op_fence,
        agent: next.clone(),
        worktree: None,
        appended_at: at.clone(),
        sandbox_event: None,
        agent_logs: vec![AgentLogKind::SignInRequired {
            url: "https://login.example.test/device".into(),
            code: Some("fixture-code".into()),
            message: None,
        }],
    };
    let mut forged = notice.clone();
    forged.fence += 1;
    let admitted = store.agent_log(&current.id, 0, 10).await.unwrap();
    assert_eq!(admitted.len(), 1);
    assert_eq!(admitted[0].seq, current.conversation.last_seq);
    assert_eq!(
        admitted[0].kind,
        AgentLogKind::Created {
            workspace_id: current.workspace_id.clone(),
            worktree_id: current.worktree_id.clone(),
        }
    );
    assert_eq!(
        store.commit_agent_work(forged).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(store.agent_log(&current.id, 0, 10).await.unwrap(), admitted);
    let expected_notice = notice.agent_logs[0].clone();
    store.commit_agent_work(notice.clone()).await.unwrap();
    assert_eq!(
        store.commit_agent_work(notice).await,
        Err(SandboxStoreError::Conflict)
    );
    let waiting = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(waiting.credential.sign_in, SandboxSignInState::Required);
    assert_eq!(waiting.revision, parent.revision + 1);
    let logs = store.agent_log(&current.id, 0, 10).await.unwrap();
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[0], admitted[0]);
    assert_eq!(logs[1].seq, next.conversation.last_seq);
    assert_eq!(logs[1].kind, expected_notice);
    let mut pausing = client.start_session().await.unwrap();
    start_transaction(&mut pausing).await.unwrap();
    let pause_snapshot = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .session(&mut pausing)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        pause_snapshot.get_i64("revision").unwrap(),
        waiting.revision as i64
    );
    let previous_notice_seq = next.conversation.last_seq;
    let previous_revision = next.revision;
    next.revision += 1;
    next.updated_at.clone_from(&at);
    next.conversation.last_seq += 1;
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: previous_revision,
            holder: claim.lease.owner_member.clone(),
            fence: claim.lease.op_fence,
            agent: next.clone(),
            worktree: None,
            appended_at: at.clone(),
            sandbox_event: None,
            agent_logs: vec![AgentLogKind::SignInRequired {
                url: "https://login.example.test/device".into(),
                code: Some("fixture-code".into()),
                message: None,
            }],
        })
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(waiting.clone())
    );
    let repeated_receipt = PublicationReceipt {
        segmented: None,
        retirement_woken: false,
        agent: next.clone(),
        worktree: None,
        logs: store
            .agent_log(&next.id, previous_notice_seq, 10)
            .await
            .unwrap(),
        event: None,
        sign_in_sandbox: Some(waiting.clone()),
    };
    assert!(reconcile_publication(&store, &repeated_receipt)
        .await
        .unwrap());
    let mut pause_candidate = waiting.clone();
    let pause_lease = operation_lease(waiting.id.as_str(), MajorOpKind::PauseSandbox, &at);
    pause_candidate
        .begin_pause(at.clone(), None, pause_lease)
        .unwrap();
    let pause_error = store
        .sandboxes
        .update_one(
            doc! { "_id": parent.id.as_str(), "revision": waiting.revision as i64 },
            doc! { "$set": crate::store::sandboxes::sandbox_replacement_fields(&pause_candidate).unwrap() },
        )
        .session(&mut pausing)
        .await
        .expect_err("even a repeated challenge invalidates an older owner-pause snapshot");
    assert!(is_transient(&pause_error));
    let _ = pausing.abort_transaction().await;
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(waiting.clone())
    );
    drop(store);

    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(next.clone())
    );
    claim.agent = next;
    claim.sandbox = waiting.clone();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    let worktree = store
        .get_worktree(&claim.worktree.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(worktree.status, WorktreeStatus::Ready);
    let completed = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(completed.credential.sign_in, SandboxSignInState::Complete);
    assert_eq!(completed.revision, waiting.revision + 1);
    let logs = store
        .agent_log(&ready.id, claim.agent.conversation.last_seq, 10)
        .await
        .unwrap();
    let event = store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let receipt = PublicationReceipt {
        segmented: None,
        retirement_woken: false,
        agent: ready,
        worktree: Some(worktree),
        logs,
        event: Some(event),
        sign_in_sandbox: Some(completed.clone()),
    };
    assert!(reconcile_publication(&store, &receipt).await.unwrap());
    let mut wrong = receipt.clone();
    wrong.sign_in_sandbox.as_mut().unwrap().credential.sign_in = SandboxSignInState::Required;
    assert!(!reconcile_publication(&store, &wrong).await.unwrap());
    client.database(&name).drop().await.unwrap();
}
