use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, DurableLiveAgentStopper,
    EmptyAgentSkillResolver,
};
use crate::sandbox::worker::{LiveAgentStopper, SandboxDependencyError, SandboxWorker};
use crate::sandbox::{LiveAgentRegistry, SandboxReconciler};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::AgentRestartDispatch;
use layer2_core::sandbox::{AgentOperationService, SandboxPolicy};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, SandboxAdapter};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_finishes_dispatched_restart_teardown_after_runtime_disappears() {
    for segmented in [false, true] {
        for terminating in [false, true] {
            exercise(segmented, terminating, false).await;
        }
    }
    exercise(false, false, true).await;
}

async fn exercise(segmented: bool, terminating: bool, missing_binding: bool) {
    let (client, name) = database("retire_dispatched_restart").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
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
    let expected = parent.revision;
    parent.runtime.as_mut().unwrap().runtime_id =
        "agent-sandbox:retirement-fixture:original-uid".into();
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    store.save_sandbox(expected, parent).await.unwrap();
    let restart = request(&stopped, &source, "retire-during-restart", [1; 32]);
    let accepted = store.schedule_agent_restart(restart.clone()).await.unwrap();
    let now = SystemTime::now();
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
    open.restart_runtime = Some(source.runtime);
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
    let stop = AgentStopRequest {
        target: AgentControlTarget::from(&armed),
        reason: AgentStopReason::SandboxRetired,
        requested_at: rfc3339_at(now),
    };
    let scheduled = store
        .schedule_agent_stop(stop.clone())
        .await
        .unwrap()
        .into_agent();
    assert_eq!(
        (scheduled.status, scheduled.work.step),
        (AgentStatus::Starting, AgentWorkStep::RestartTeardown)
    );
    assert_eq!(scheduled.work.cleanup_debt, armed.work.cleanup_debt);
    assert_eq!(
        store.schedule_agent_stop(stop).await.unwrap(),
        AgentControlResult::Existing(scheduled.clone())
    );
    if missing_binding {
        let revision = retiring.revision;
        retiring.runtime = None;
        retiring.revision += 1;
        store
            .save_sandbox(revision, retiring.clone())
            .await
            .unwrap();
    }

    // The persisted source identifies a runtime that the provider no longer lists.
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = Arc::new(adapter);
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    let policy = SandboxPolicy::default();
    let reconciler = SandboxReconciler::new(
        store.clone(),
        adapter.clone(),
        Arc::new(policy.clone()),
        "test".into(),
    );
    let registry = Arc::new(LiveAgentRegistry::default());
    let operations = AgentOperationService::new(store.clone(), registry.clone());
    let updates = DurableAgentUpdateRecorder::new(store.clone());
    let child = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter,
            registry: registry.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            operations,
            updates,
        },
        AgentWorkerConfig::new("teardown-worker", "test"),
    );
    reconciler.initialize(now).await.unwrap();
    child.run_one(&scheduled.id, now).await.unwrap();
    let agent = store.get_agent(&stopped.id).await.unwrap().unwrap();
    let sandbox = store.get_sandbox(&retiring.id).await.unwrap().unwrap();
    let stop_gate = DurableLiveAgentStopper::new(store.clone(), registry)
        .stop_live_agents(&sandbox, None, "retirement-stop")
        .await;
    let failure = store
        .agent_log(&agent.id, 0, 20)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .find_map(|entry| match entry.kind {
            AgentLogKind::WorkStepFailed { step, failure } => Some((step, failure.class)),
            _ => None,
        });
    assert_eq!(
        (matches!(stop_gate, Err(SandboxDependencyError::AgentsStopping)), agent.status),
        (true, AgentStatus::Starting),
        "sandbox_step={:?}, agent_step={:?}, attempts={}, failure={failure:?}, stop_gate={stop_gate:?}",
        sandbox.work.step,
        agent.work.step,
        agent.work.attempts,
    );
    assert_eq!(agent.work.cleanup_debt, scheduled.work.cleanup_debt);
    if missing_binding {
        let worker =
            crate::sandbox::restart_retirement_fixture(store.clone(), None, true, true).await;
        for _ in 0..4 {
            run_due(&worker, &retiring.id).await;
        }
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
        let parent = store.get_sandbox(&retiring.id).await.unwrap().unwrap();
        assert_eq!(parent.work.step, SandboxWorkStep::StopAgents);
        assert!(parent.runtime.is_none());
        client.database(&name).drop().await.unwrap();
        return;
    }
    if !terminating {
        let unproved =
            crate::sandbox::restart_retirement_fixture(store.clone(), None, true, false).await;
        for _ in 0..4 {
            run_due(&unproved, &retiring.id).await;
        }
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            store
                .get_sandbox(&retiring.id)
                .await
                .unwrap()
                .unwrap()
                .runtime,
            retiring.runtime
        );

        let mut replacement = retiring.clone();
        replacement.runtime.as_mut().unwrap().runtime_id =
            "agent-sandbox:retirement-fixture:replacement-uid".into();
        let disabled = crate::sandbox::restart_retirement_fixture(
            store.clone(),
            Some(&replacement),
            false,
            true,
        )
        .await;
        run_due(&disabled, &retiring.id).await;
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        let replaced = crate::sandbox::restart_retirement_fixture(
            store.clone(),
            Some(&replacement),
            true,
            true,
        )
        .await;
        run_due(&replaced, &retiring.id).await;
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            store
                .get_sandbox(&retiring.id)
                .await
                .unwrap()
                .unwrap()
                .runtime,
            retiring.runtime
        );
    }
    let successor_store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let parent_worker = crate::sandbox::restart_retirement_fixture(
        successor_store.clone(),
        terminating.then_some(&retiring),
        true,
        true,
    )
    .await;
    for _ in 0..10 {
        run_due(&parent_worker, &retiring.id).await;
        let current = successor_store
            .get_sandbox(&retiring.id)
            .await
            .unwrap()
            .unwrap();
        assert!(
            current.work.lease.is_none(),
            "a completed retirement attempt left a claim at {:?}, terminating={terminating}",
            current.work.step
        );
        if current.status == SandboxStatus::Retired {
            break;
        }
    }
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let retired = reopened.get_sandbox(&retiring.id).await.unwrap().unwrap();
    let settled = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    assert!(!parent_worker
        .run_one(&retiring.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(
        reopened.prepare_agent_restart_dispatch(dispatch).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        reopened.schedule_agent_restart(restart).await.unwrap(),
        accepted
    );
    assert_eq!(
        reopened.get_agent(&agent.id).await.unwrap(),
        Some(settled.clone())
    );
    client.database(&name).drop().await.unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired, "{:?}", retired.work);
    assert_eq!(settled.status, AgentStatus::Stopped);
    assert_eq!(settled.stop_reason, Some(AgentStopReason::SandboxRetired));
    assert!(settled.work.cleanup_debt.is_empty());
    assert!(settled.work.receipts.is_empty());
}

async fn run_due(worker: &SandboxWorker, sandbox: &SandboxId) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !worker.run_one(sandbox, SystemTime::now()).await.unwrap() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("parent becomes eligible for the next retirement attempt");
}
