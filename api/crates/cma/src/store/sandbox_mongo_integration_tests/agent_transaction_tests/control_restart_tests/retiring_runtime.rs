use super::retiring_runtime_capture::{
    arm_restart, exercise_restart_seal, finish_sealed_retirement, prepare_native_parent,
    settle_confirmed_home,
};
use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetireTarget, RetirementOutcome};
use crate::store::agent_control_receipt::DELETE_RECEIPT_FIELD;
use crate::store::outbox_debts::DebtPayload;
use layer2_core::rfc3339_at;
use mongodb::bson::DateTime;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_finishes_dispatched_restart_teardown_after_runtime_disappears() {
    for segmented in [false, true] {
        for original_present in [false, true] {
            exercise_restart_seal(segmented, original_present, false, false).await;
        }
    }
    exercise_restart_seal(false, false, true, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_retirement_finality_preserves_accepted_delete_in_both_log_formats() {
    for segmented in [false, true] {
        let (client, name) = database("retire_native_restart_delete").await;
        crate::store::MongoOperationStore::open_for_test(&client, &name)
            .await
            .unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (mut stopped, mut source) = stopped_agent(&store).await;
        if segmented {
            cancellation::adopt(&client, &name, &store, &stopped).await;
            stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
        }
        let mut parent = store
            .get_sandbox(&stopped.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let provider = prepare_native_parent(&store, &mut parent, &mut source).await;
        let now = SystemTime::now();
        let (restart, accepted, dispatch) =
            arm_restart(&store, &stopped, &source, &parent, now).await;
        let request = AgentDeleteRequest {
            target: AgentControlTarget::from(&dispatch.claimed),
            requested_at: rfc3339_at(now),
        };
        let admitted = store
            .schedule_agent_delete(request.clone())
            .await
            .unwrap()
            .into_agent();
        assert_eq!(admitted.status, AgentStatus::Deleting);
        let before = agent_row(&store, &admitted.id).await;
        let receipt = before.get_document(DELETE_RECEIPT_FIELD).unwrap();
        let delete_lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
            mongodb::bson::deserialize_from_document(
                before.get_document("op_lease").unwrap().clone(),
            )
            .unwrap();
        assert_eq!(
            delete_lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::DeleteAgent
        );
        assert_eq!(receipt.get_str("operation_id").unwrap(), delete_lease.op_id);
        let history = store.agent_log(&admitted.id, 0, 100).await.unwrap();

        let now_ms = DateTime::now().timestamp_millis();
        let retire = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "fixture-retire-after-agent-delete",
            member: "fixture-retiring-manager",
            now_ms,
        };
        let RetirementOutcome::Sealed(seal) = store
            .seal_retirement_with_wake(&retire, |_, _| {})
            .await
            .unwrap()
        else {
            panic!("the parent must seal after the Agent Delete was accepted");
        };
        let peer = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let sealed = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(sealed.status, SandboxStatus::Retiring);
        assert_eq!(sealed.runtime, parent.runtime);
        assert_eq!(sealed.lifecycle.home, parent.lifecycle.home);
        let terminal = peer.get_agent(&admitted.id).await.unwrap().unwrap();
        assert_eq!(terminal.status, AgentStatus::Deleted);
        assert_eq!(terminal.worktree_id, admitted.worktree_id);
        assert_eq!(
            terminal.conversation.conversation_id,
            admitted.conversation.conversation_id
        );
        let events = peer.agent_log(&admitted.id, 0, 100).await.unwrap();
        assert!(events.starts_with(&history));
        assert_eq!(events.last().unwrap().seq, terminal.conversation.last_seq);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event.kind, AgentLogKind::Deleted))
                .count(),
            1
        );
        assert_eq!(
            agent_row(&peer, &admitted.id)
                .await
                .get_document(DELETE_RECEIPT_FIELD)
                .unwrap(),
            receipt
        );
        assert_eq!(
            peer.schedule_agent_delete(request.clone()).await.unwrap(),
            AgentControlResult::Existing(terminal.clone())
        );

        let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
        let due = peer
            .outbox_debts()
            .due_in(&[shard], now_ms, 10)
            .await
            .unwrap();
        let [home] = due.as_slice() else {
            panic!("expected only the original native home debt");
        };
        let DebtPayload::Home(debt) = &home.payload else {
            panic!("expected a confirmed native home");
        };
        assert_eq!(debt.home, sealed.lifecycle.home.as_ref().unwrap().request);
        let target = RetireTarget {
            sandbox_id: &seal.sandbox_id,
            owner: &seal.owner,
            op_id: &seal.op_id,
            write_fence: seal.op_fence,
        };
        settle_confirmed_home(&peer, &provider, home, &target, &sealed, !segmented).await;
        let retired = finish_sealed_retirement(&peer, &parent.id).await;
        assert!(retired.lifecycle.home.unwrap().released);
        assert_eq!(
            peer.prepare_agent_restart_dispatch(dispatch).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            peer.schedule_agent_restart(restart).await.unwrap(),
            accepted
        );
        assert_eq!(
            peer.schedule_agent_delete(request).await.unwrap(),
            AgentControlResult::Existing(terminal.clone())
        );
        assert_eq!(
            peer.get_agent(&admitted.id).await.unwrap().as_ref(),
            Some(&terminal)
        );
        assert_eq!(peer.agent_log(&admitted.id, 0, 100).await.unwrap(), events);
        assert_eq!(
            peer.agent_log_prefix_with_tail(&terminal)
                .await
                .unwrap()
                .unwrap(),
            events
        );
        assert_eq!(
            agent_row(&peer, &admitted.id)
                .await
                .get_document(DELETE_RECEIPT_FIELD)
                .unwrap(),
            receipt
        );
        client.database(&name).drop().await.unwrap();
    }
}

async fn agent_row(store: &MongoSandboxStore, id: &AgentId) -> Document {
    store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap()
}
