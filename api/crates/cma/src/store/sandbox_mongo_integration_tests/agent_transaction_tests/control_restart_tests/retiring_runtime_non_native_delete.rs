use super::retiring_runtime::run_due;
use super::retiring_runtime_capture::assert_sidecars_present;
use super::retiring_runtime_non_native::NonNativeHomes;
use super::*;
use crate::sandbox::binding_lifecycle_test_support::DurableLiveAgentStopper;
use crate::sandbox::worker::{LiveAgentStopper, SandboxDependencyError};
use crate::sandbox::{LiveAgentRegistry, SandboxReconciler};
use crate::store::{
    agent_control_receipt::{DELETE_RECEIPT_FIELD, RESTART_PREDECESSOR_FIELD, STOP_RECEIPT_FIELD},
    agent_control_transaction::{
        restart::ACTIVE_RESTART_FIELD, restart_cancel::TEARDOWN, restart_dispatch::DISPATCH_FIELD,
        restart_teardown::FINISHED,
    },
    agent_log_integrity::INTEGRITY_FIELD,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentRestartAcceptance, AgentRestartDispatch};
use layer2_core::sandbox::SandboxPolicy;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{
    AgentOpenRequest, AgentProcessAction, RuntimeProvisionRequest, SandboxAdapter,
};

struct DeleteTeardownFixture {
    retiring: Sandbox,
    scheduled: Agent,
    restart: AgentRestartRequest,
    accepted: AgentRestartAcceptance,
    dispatch: AgentRestartDispatch,
    original_delete: AgentDeleteRequest,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn non_native_retirement_preserves_accepted_delete_in_both_log_formats() {
    for segmented in [false, true] {
        exercise_non_native_delete(segmented).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn native_retirement_finality_preserves_accepted_delete_in_both_log_formats() {
    for segmented in [false, true] {
        exercise_native_delete(segmented).await;
    }
}

async fn load_sandbox(store: &MongoSandboxStore, id: &SandboxId) -> Sandbox {
    store.get_sandbox(id).await.unwrap().unwrap()
}

async fn load_agent(store: &MongoSandboxStore, id: &AgentId) -> Agent {
    store.get_agent(id).await.unwrap().unwrap()
}

async fn open_fixture(
    prefix: &str,
    segmented: bool,
) -> (
    Client,
    String,
    Arc<MongoSandboxStore>,
    Agent,
    AgentRestartSource,
    Sandbox,
) {
    let (client, name) = database(prefix).await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (mut stopped, source) = stopped_agent(&store).await;
    if segmented {
        cancellation::adopt(&client, &name, &store, &stopped).await;
        stopped = load_agent(&store, &stopped.id).await;
    }
    let parent = load_sandbox(&store, &stopped.sandbox_id).await;
    (client, name, store, stopped, source, parent)
}

async fn exercise_non_native_delete(segmented: bool) {
    let (client, name, store, stopped, mut source, mut parent) =
        open_fixture("retire_non_native_restart_delete", segmented).await;
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = Arc::new(adapter.with_home_volumes(Arc::new(NonNativeHomes)));
    let spec = crate::sandbox::sandbox_spec(&parent, "test").unwrap();
    let pinned_handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec))
        .await
        .unwrap();
    assert!(!pinned_handle.as_str().starts_with("agent-sandbox:"));
    let pinned_boot_id = adapter
        .runtime_status(&pinned_handle)
        .await
        .unwrap()
        .boot_id;

    let expected = parent.revision;
    let binding = parent.runtime.as_mut().unwrap();
    binding.runtime_id = pinned_handle.0.clone();
    binding.runtime_version = CodexSandboxSpec::default().deployment.image.uri;
    binding.boot_id = Some(pinned_boot_id.clone());
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    source.runtime.boot_id = pinned_boot_id;
    store.save_sandbox(expected, parent.clone()).await.unwrap();

    let now = SystemTime::now();
    let fixture = seed_dispatched_delete_teardown(
        &store,
        &parent,
        &stopped,
        &source,
        "retire-delete-fix-forward",
        now,
    )
    .await;

    let new_reconciler = || {
        SandboxReconciler::new(
            store.clone(),
            adapter.clone(),
            Arc::new(SandboxPolicy::default()),
            "test".into(),
        )
    };

    // Refusal while pinned non-native runtime is still present in inventory.
    new_reconciler().initialize(now).await.unwrap();
    assert_eq!(
        store.get_agent(&fixture.scheduled.id).await.unwrap(),
        Some(fixture.scheduled.clone())
    );
    assert_sidecars_present(&store, &fixture.scheduled.id).await;

    // Fresh provider inventory absence settles RestartTeardown and preserves Delete.
    adapter.teardown(&pinned_handle).await.unwrap();
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    new_reconciler().initialize(now).await.unwrap();

    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let settled_sandbox = load_sandbox(&reopened, &fixture.retiring.id).await;
    assert_eq!(
        (settled_sandbox.status, settled_sandbox.work.step),
        (SandboxStatus::Retiring, SandboxWorkStep::StopAgents)
    );
    assert!(settled_sandbox.runtime.is_none());

    let settled = assert_settled_delete_reopened(
        &reopened,
        &settled_sandbox,
        &fixture,
        "non_native_retirement_inventory",
        segmented,
        now,
    )
    .await;

    // Re-running the reconciler leaves both aggregates untouched.
    new_reconciler().initialize(now).await.unwrap();
    assert_eq!(load_agent(&reopened, &settled.id).await, settled);
    assert_eq!(
        load_sandbox(&reopened, &fixture.retiring.id).await,
        settled_sandbox
    );
    client.database(&name).drop().await.unwrap();
}

async fn exercise_native_delete(segmented: bool) {
    let (client, name, store, stopped, mut source, mut parent) =
        open_fixture("retire_native_restart_delete", segmented).await;
    let expected = parent.revision;
    parent.runtime.as_mut().unwrap().runtime_id =
        "agent-sandbox:retirement-fixture:original-uid".into();
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    store.save_sandbox(expected, parent.clone()).await.unwrap();

    let now = SystemTime::now();
    let fixture = seed_dispatched_delete_teardown(
        &store,
        &parent,
        &stopped,
        &source,
        "retire-native-delete-fix-forward",
        now,
    )
    .await;

    let successor_store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let parent_worker =
        crate::sandbox::restart_retirement_fixture(successor_store.clone(), None, true, true).await;
    for _ in 0..10 {
        run_due(&parent_worker, &fixture.retiring.id).await;
        let current = load_sandbox(&successor_store, &fixture.retiring.id).await;
        assert!(current.work.lease.is_none());
        if current.status == SandboxStatus::Retired {
            break;
        }
    }

    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let retired = load_sandbox(&reopened, &fixture.retiring.id).await;
    assert_eq!(retired.status, SandboxStatus::Retired, "{:?}", retired.work);
    assert!(retired.runtime.is_none());

    let settled = assert_settled_delete_reopened(
        &reopened,
        &retired,
        &fixture,
        "native_retirement_finality",
        segmented,
        now,
    )
    .await;

    assert!(!parent_worker
        .run_one(&fixture.retiring.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(load_agent(&reopened, &settled.id).await, settled);
    client.database(&name).drop().await.unwrap();
}

async fn seed_dispatched_delete_teardown(
    store: &Arc<MongoSandboxStore>,
    parent: &Sandbox,
    stopped: &Agent,
    source: &AgentRestartSource,
    key: &str,
    now: SystemTime,
) -> DeleteTeardownFixture {
    // 1) Dispatched Open on the restarted Agent.
    let restart = request(stopped, source, key, [2; 32]);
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
    dispatch.claimed = armed.clone();
    dispatch.work = store.agent_restart_work(&armed).await.unwrap();

    // 2) Accepted Delete takes ownership of RestartTeardown before parent retirement.
    let original_delete = AgentDeleteRequest {
        target: AgentControlTarget::from(&armed),
        requested_at: rfc3339_at(now),
    };
    let scheduled = store
        .schedule_agent_delete(original_delete.clone())
        .await
        .unwrap()
        .into_agent();
    assert_eq!(scheduled.status, AgentStatus::Starting);
    assert_eq!(scheduled.work.step, AgentWorkStep::RestartTeardown);
    assert_eq!(
        scheduled.requested_stop_reason,
        Some(AgentStopReason::Owner)
    );
    assert_eq!(scheduled.work.cleanup_debt, armed.work.cleanup_debt);
    assert_sidecars_present(store, &scheduled.id).await;

    // 3) Parent Sandbox enters retirement while Delete still owns RestartTeardown.
    let mut retiring = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = retiring.revision;
    retiring.begin_retirement(rfc3339_at(now)).unwrap();
    store
        .save_sandbox(revision, retiring.clone())
        .await
        .unwrap();

    let registry = Arc::new(LiveAgentRegistry::default());
    let stop = DurableLiveAgentStopper::new(store.clone(), registry)
        .stop_live_agents(&retiring, None, "retirement-delete-still-live")
        .await;
    assert!(
        matches!(stop, Err(SandboxDependencyError::AgentsStopping)),
        "{stop:?}"
    );
    assert_eq!(
        store.get_agent(&scheduled.id).await.unwrap(),
        Some(scheduled.clone())
    );

    DeleteTeardownFixture {
        retiring,
        scheduled,
        restart,
        accepted,
        dispatch,
        original_delete,
    }
}

async fn load_agent_row(store: &MongoSandboxStore, id: &AgentId) -> Document {
    store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap()
}

async fn assert_settled_delete_reopened(
    reopened: &MongoSandboxStore,
    settled_sandbox: &Sandbox,
    fixture: &DeleteTeardownFixture,
    expected_proof_kind: &str,
    segmented: bool,
    now: SystemTime,
) -> Agent {
    let settled = reopened
        .get_agent(&fixture.scheduled.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.status, AgentStatus::Stopped);
    assert_eq!(settled.stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(settled.requested_stop_reason, None);
    assert!(settled.stopped_at.is_some());
    assert_eq!(settled.work.step, AgentWorkStep::EnsureProcessClosed);
    assert!(settled.work.lease.is_none());
    assert!(settled.work.cleanup_debt.is_empty());
    assert!(settled.work.receipts.is_empty());
    assert_eq!(settled.revision, fixture.scheduled.revision + 2);

    let row = load_agent_row(reopened, &settled.id).await;
    let settled_rev = i64::try_from(settled.revision).unwrap();
    assert!(row.get_bool("work_pending").unwrap());
    assert_eq!(row.get_i64("revision").unwrap(), settled_rev);

    let finished = row
        .get_document(FINISHED)
        .expect("FINISHED receipt missing");
    assert_eq!(
        finished
            .get_document("proof")
            .unwrap()
            .get_str("kind")
            .unwrap(),
        expected_proof_kind
    );
    assert_eq!(finished.get_i64("revision").unwrap(), settled_rev);

    let delete_receipt = row
        .get_document(DELETE_RECEIPT_FIELD)
        .expect("DELETE receipt missing");
    assert_eq!(
        delete_receipt.get_str("operation_id").unwrap(),
        finished.get_str("operation_id").unwrap()
    );
    assert_eq!(
        delete_receipt.get_i64("scheduled_revision").unwrap(),
        settled_rev
    );
    let request_doc = delete_receipt.get_document("request").unwrap();
    assert_eq!(request_doc.get_str("kind").unwrap(), "delete");
    let target_doc = request_doc
        .get_document("request")
        .unwrap()
        .get_document("target")
        .unwrap();
    assert_eq!(target_doc.get_str("expected_status").unwrap(), "stopped");
    let target: AgentControlTarget =
        mongodb::bson::deserialize_from_document(target_doc.clone()).unwrap();
    assert_eq!(
        (target.expected_status, target.expected_revision),
        (AgentStatus::Stopped, settled.revision - 1)
    );
    assert!(!row.contains_key(STOP_RECEIPT_FIELD));

    for key in [
        ACTIVE_RESTART_FIELD,
        DISPATCH_FIELD,
        TEARDOWN,
        RESTART_PREDECESSOR_FIELD,
    ] {
        assert!(!row.contains_key(key), "sidecar {key} must be cleared");
    }
    assert!(read_control_receipts(&row, &settled).is_ok());
    if !segmented {
        let integrity = row
            .get_document(INTEGRITY_FIELD)
            .expect("legacy integrity missing");
        assert_eq!(
            integrity.get_i64("bound_agent_revision").unwrap(),
            settled_rev
        );
    }

    let logs = reopened.agent_log(&settled.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.last().map(|e| e.seq),
        Some(settled.conversation.last_seq)
    );
    assert!(logs
        .iter()
        .any(|e| matches!(&e.kind, AgentLogKind::Stopped { reason } if reason == "owner")));
    let prefix = reopened
        .agent_log_prefix_with_tail(&settled)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prefix.len(), logs.len());

    // Replay checks must produce zero second effect.
    let mut prev_target = AgentControlTarget::from(&settled);
    prev_target.expected_revision = settled.revision - 1;
    for replay in [
        AgentDeleteRequest {
            target: AgentControlTarget::from(&settled),
            requested_at: rfc3339_at(now),
        },
        fixture.original_delete.clone(),
        AgentDeleteRequest {
            target: prev_target,
            requested_at: rfc3339_at(now),
        },
    ] {
        assert_eq!(
            reopened.schedule_agent_delete(replay).await.unwrap(),
            AgentControlResult::Existing(settled.clone())
        );
    }
    assert_eq!(
        reopened
            .prepare_agent_restart_dispatch(fixture.dispatch.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        reopened
            .schedule_agent_restart(fixture.restart.clone())
            .await
            .unwrap(),
        fixture.accepted
    );
    let stop_gate = DurableLiveAgentStopper::new(
        Arc::new(reopened.clone()),
        Arc::new(LiveAgentRegistry::default()),
    )
    .stop_live_agents(settled_sandbox, None, "retirement-delete-stop-complete")
    .await;
    assert!(stop_gate.is_ok(), "{stop_gate:?}");

    assert_eq!(
        reopened.get_agent(&settled.id).await.unwrap(),
        Some(settled.clone())
    );
    let final_row = load_agent_row(reopened, &settled.id).await;
    assert_eq!(
        final_row.get(DELETE_RECEIPT_FIELD),
        row.get(DELETE_RECEIPT_FIELD)
    );
    assert_eq!(final_row.get(FINISHED), row.get(FINISHED));
    settled
}
