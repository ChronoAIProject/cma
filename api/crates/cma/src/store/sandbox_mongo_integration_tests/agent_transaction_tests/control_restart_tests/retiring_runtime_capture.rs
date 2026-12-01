use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::outbox_debts::DebtPayload;
use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_control_transaction::{
        restart::ACTIVE_RESTART_FIELD, restart_cancel::TEARDOWN, restart_dispatch::DISPATCH_FIELD,
        restart_teardown::FINISHED,
    },
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentRestartAcceptance, AgentRestartDispatch};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};
use mongodb::bson::DateTime;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_seal_keeps_the_exact_runtime_and_restart_custody_before_finality() {
    for segmented in [false, true] {
        let (client, name) = database("retire_restart_seal").await;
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
        let home = crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
            &parent.id,
        );
        let home_identity = home.attachment().unwrap().identity().unwrap();
        let binding = parent.runtime.as_mut().unwrap();
        binding.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        binding.runtime_version = home
            .native_pool
            .as_ref()
            .unwrap()
            .request
            .pool
            .spec
            .image
            .uri
            .clone();
        parent.lifecycle.home = Some(Box::new(home));
        parent.revision += 1;
        source.sandbox_revision = parent.revision;
        source.runtime.runtime.home_identity = home_identity.clone();
        store.sandboxes.update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        ).await.unwrap();

        let now = SystemTime::now();
        let (request, accepted, dispatch) =
            arm_restart(&store, &stopped, &source, &parent, now).await;
        let history = store.agent_log(&stopped.id, 0, 50).await.unwrap();
        let now_ms = DateTime::now().timestamp_millis();
        let retire = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "fixture-retire-with-armed-restart",
            member: "fixture-retiring-manager",
            now_ms,
        };
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&retire, |_, _| {})
            .await
            .unwrap()
        else {
            panic!("the first retirement must seal the armed restart");
        };

        let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
        let sealed_parent = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(sealed_parent.status, SandboxStatus::Retiring);
        assert_eq!(sealed_parent.runtime, parent.runtime);
        assert_eq!(sealed_parent.lifecycle.home, parent.lifecycle.home);
        let terminal = peer.get_agent(&stopped.id).await.unwrap().unwrap();
        assert_eq!(terminal.status, AgentStatus::Deleted);
        assert_eq!(terminal.worktree_id, stopped.worktree_id);
        assert_eq!(
            terminal.conversation.conversation_id,
            stopped.conversation.conversation_id
        );
        let log = peer.agent_log(&stopped.id, 0, 50).await.unwrap();
        assert!(log.starts_with(&history));
        assert_eq!(
            log.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
                .count(),
            1
        );
        assert_eq!(
            peer.prepare_agent_restart_dispatch(dispatch).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            peer.schedule_agent_restart(request).await.unwrap(),
            accepted
        );

        let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
        let due = peer
            .outbox_debts()
            .due_in(&[shard], now_ms, 10)
            .await
            .unwrap();
        let mut homes = due.iter().filter_map(|debt| match &debt.payload {
            DebtPayload::Home(target) => Some((debt, target)),
            _ => None,
        });
        let (debt, exact_home) = homes.next().unwrap();
        assert!(homes.next().is_none());
        assert_eq!(
            exact_home.home,
            parent
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .request
        );
        assert_eq!(
            debt.debt_key,
            layer2_core::DeterministicKeyTree::new(
                parent.id.as_str(),
                retire.op_id,
                receipt.op_fence,
            )
            .compensation_debt_key(layer2_core::CompensationDebtKind::HomeStorageRelease)
        );

        let target = RetireTarget {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: &receipt.op_id,
            write_fence: receipt.op_fence,
        };
        assert_eq!(
            peer.publish_retirement(&target, now_ms, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(
            peer.seal_retirement_with_wake(&retire, |_, _| {})
                .await
                .unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
        assert_eq!(
            peer.get_sandbox(&parent.id).await.unwrap(),
            Some(sealed_parent)
        );
        assert_eq!(peer.get_agent(&stopped.id).await.unwrap(), Some(terminal));
        assert_eq!(peer.agent_log(&stopped.id, 0, 50).await.unwrap(), log);
        client.database(&name).drop().await.unwrap();
    }
}

async fn arm_restart(
    store: &MongoSandboxStore,
    stopped: &Agent,
    source: &AgentRestartSource,
    parent: &Sandbox,
    now: SystemTime,
) -> (
    AgentRestartRequest,
    AgentRestartAcceptance,
    AgentRestartDispatch,
) {
    let request = request(stopped, source, "retire-fix-forward", [1; 32]);
    let accepted = store.schedule_agent_restart(request.clone()).await.unwrap();
    let claimed = store
        .claim_agent_work(
            &stopped.id,
            "fixture-original-restart",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let work = store.agent_restart_work(&claimed).await.unwrap();
    let tree = store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let mut open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(claimed.id.as_str(), accepted.next_incarnation),
        crate::sandbox::runtime_options(&claimed, parent, &tree),
        Some(source.conversation_id.clone()),
    );
    open.restart_runtime = Some(source.runtime.clone());
    let mut dispatch = AgentRestartDispatch {
        claimed,
        work,
        open,
        dispatched_at: rfc3339_at(now),
    };
    let armed = store
        .prepare_agent_restart_dispatch(dispatch.clone())
        .await
        .unwrap();
    dispatch.work = store.agent_restart_work(&armed).await.unwrap();
    dispatch.claimed = armed;
    (request, accepted, dispatch)
}

pub(super) async fn seed_dispatched_teardown(
    store: &MongoSandboxStore,
    stopped: &Agent,
    source: &AgentRestartSource,
    now: SystemTime,
) -> (
    Sandbox,
    Agent,
    AgentRestartRequest,
    AgentRestartAcceptance,
    AgentRestartDispatch,
) {
    let mut retiring = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let (restart, accepted, dispatch) = arm_restart(store, stopped, source, &retiring, now).await;
    let armed = &dispatch.claimed;
    let revision = retiring.revision;
    retiring.begin_retirement(rfc3339_at(now)).unwrap();
    store
        .save_sandbox(revision, retiring.clone())
        .await
        .unwrap();
    let scheduled = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(armed),
            reason: AgentStopReason::SandboxRetired,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(
        (scheduled.status, scheduled.work.step),
        (AgentStatus::Starting, AgentWorkStep::RestartTeardown)
    );
    (retiring, scheduled, restart, accepted, dispatch)
}

pub(super) async fn assert_sidecars_present(store: &MongoSandboxStore, id: &AgentId) {
    let row = store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(FINISHED));
    for key in [
        ACTIVE_RESTART_FIELD,
        DISPATCH_FIELD,
        TEARDOWN,
        RESTART_PREDECESSOR_FIELD,
    ] {
        assert!(row.contains_key(key), "sidecar {key} must remain intact");
    }
}
