use super::*;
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn offer_capture_preserves_pinned_runtime_after_early_native_teardown() {
    let (client, name) = database("retire_offer_capture").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (stopped, mut source) = stopped_agent(&store).await;
    let mut parent = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = parent.revision;
    parent.runtime.as_mut().unwrap().runtime_id =
        "agent-sandbox:retirement-fixture:original-uid".into();
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    store.save_sandbox(expected, parent).await.unwrap();
    let now = SystemTime::now();
    let (retiring, scheduled, _, _, _) =
        seed_dispatched_teardown(&store, &stopped, &source, now).await;

    let worker =
        crate::sandbox::restart_retirement_capture_fixture(store.clone(), Some(&retiring)).await;
    assert!(worker
        .run_one(&retiring.id, SystemTime::now())
        .await
        .unwrap());

    let row = store
        .sandboxes
        .find_one(doc! {"_id": retiring.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let capture = row
        .get_document("native_retirement_capture_v1")
        .expect("offer_capture must receive the preserved pinned runtime identity");
    assert_eq!(
        capture
            .get_document("parent")
            .unwrap()
            .get_document("runtime")
            .unwrap()
            .get_str("runtime_id")
            .unwrap(),
        "agent-sandbox:retirement-fixture:original-uid"
    );
    let slot = capture.get_array("slots").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(
        slot.get_document("child")
            .unwrap()
            .get_str("agent")
            .unwrap(),
        scheduled.id.as_str()
    );
    assert_eq!(
        slot.get_document("state")
            .unwrap()
            .get_str("phase")
            .unwrap(),
        "offered"
    );
    let after = store.get_sandbox(&retiring.id).await.unwrap().unwrap();
    assert_eq!(after.runtime, retiring.runtime);
    client.database(&name).drop().await.unwrap();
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
    let restart = request(stopped, source, "retire-fix-forward", [1; 32]);
    let accepted = store.schedule_agent_restart(restart.clone()).await.unwrap();
    let claimed = store
        .claim_agent_work(
            &stopped.id,
            "restart-worker",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let work = store.agent_restart_work(&claimed).await.unwrap();
    let mut retiring = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let tree = store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let mut open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(claimed.id.as_str(), accepted.next_incarnation),
        crate::sandbox::runtime_options(&claimed, &retiring, &tree),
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
    dispatch.claimed = armed.clone();
    dispatch.work = store.agent_restart_work(&armed).await.unwrap();
    let revision = retiring.revision;
    retiring.begin_retirement(rfc3339_at(now)).unwrap();
    store
        .save_sandbox(revision, retiring.clone())
        .await
        .unwrap();
    let scheduled = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&armed),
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
