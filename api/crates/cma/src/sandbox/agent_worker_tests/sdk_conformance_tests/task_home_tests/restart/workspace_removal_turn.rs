use super::*;
use crate::projections::UnavailableSandboxResources;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::budget_test_fixture::OwnerStopBudgetFixture;
use layer2_core::sandbox::store::WorkspaceAdmissionStore as _;
use layer2_core::sandbox::{AgentReadService, AgentTurnOutcome};
use layer2_core::{Caller, Capability};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn workspace_removal_settles_an_active_turn_once() {
    for segmented in [false, true] {
        Box::pin(exercise(segmented, true)).await;
    }
    Box::pin(exercise(false, false)).await;
}

async fn exercise(segmented: bool, settlement_enabled: bool) {
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_workspace_turn_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_segment_adoption_enabled(segmented)
            .with_renewable_work(segmented),
    );
    let skills = Arc::new(EmptyAgentSkillResolver);
    let mut harness =
        Harness::with_store_services_home(store.clone(), skills.clone(), 1, None, true).await;
    let sandbox = store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let close_proofs = Arc::new(AtomicUsize::new(0));
    harness.adapter = Arc::new(skill_home::with_bound_home(
        CodexAdapter::new(
            Arc::new(RuntimeBoundary {
                backend: harness.backend.clone(),
                prompts: Arc::default(),
                lose_prompt_response: false,
                close_proofs: Some(close_proofs.clone()),
                restart_supported: Arc::new(AtomicBool::new(false)),
                close_refusal: Arc::default(),
                replay_restart_history: false,
                touch_sandbox_on_restart: None,
            }),
            CodexSandboxSpec::default(),
        ),
        sandbox.lifecycle.home.as_deref().unwrap(),
    ));
    let operations = AgentOperationService::new(store.clone(), harness.registry.clone());
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    config.stop_settlement.owner = true;
    config.stop_settlement.workspace_removal = settlement_enabled;
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: harness.adapter.clone(),
            skills,
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: operations.clone(),
        },
        config,
    );
    harness.now = SystemTime::now();
    let agent = harness.admit("workspace-turn", Vec::new()).await;
    let ready = harness.drive_ready(&agent.id).await;
    if segmented {
        crate::store::skill_result_test_support::enable_segments(&store, &ready).await;
        let identity = layer2_core::sandbox::store::AgentLogPublicationIdentity {
            key: "workspace-removal-adoption".into(),
            appended_at: layer2_core::now_rfc3339(),
            fingerprint: [2; 32],
        };
        store
            .append_agent_log_keyed(
                &ready.id,
                &identity,
                AgentLogKind::WorkStepCompleted {
                    step: AgentWorkStep::None,
                },
            )
            .await
            .unwrap();
        crate::store::skill_result_test_support::assert_format(&store, &ready.id, true).await;
    }
    let caller = Caller {
        subject: agent.owner.clone(),
        authorization: layer2_core::Authorization::new([Capability::UseOwnSandboxes]),
    };
    operations
        .send_message(&caller, &agent.id, "Keep this turn active".into())
        .await
        .unwrap();
    let working = harness.stored(&agent.id).await;
    assert_eq!(working.status, AgentStatus::Working);
    let turn = working.conversation.active_turn.unwrap();
    let budget = OwnerStopBudgetFixture::reserve(&store, &working, turn).await;

    let remove = || {
        store.begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            layer2_core::now_rfc3339(),
        )
    };
    assert_eq!(remove().await.unwrap().status, WorkspaceStatus::Removing);
    let worker = || {
        WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: store.clone(),
                adapter: harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("workspace-removal", DEPLOYMENT_ID).with_replicas(segmented),
        )
    };
    let workspace_id = &harness.workspace.id;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let now = SystemTime::now();
            if store
                .get_workspace(workspace_id)
                .await
                .unwrap()
                .unwrap()
                .status
                == WorkspaceStatus::Removed
            {
                break;
            }
            worker().run_one(workspace_id, now).await.unwrap();
            harness.worker.run_one(&agent.id, now).await.unwrap();
            // Workspace acquisition checks Mongo server time against its durable wake.
            tokio::time::sleep(Duration::from_millis(1100)).await;
        }
    })
    .await
    .expect("workspace removal and child cleanup should finish");
    assert_eq!(remove().await.unwrap().status, WorkspaceStatus::Removed);
    assert!(!worker()
        .run_one(&harness.workspace.id, SystemTime::now())
        .await
        .unwrap());
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(
        deleted.conversation.active_turn,
        (!settlement_enabled).then_some(turn)
    );
    let reads = AgentReadService::new(store.clone(), Arc::new(UnavailableSandboxResources));
    let transcript = reads.transcript(&caller, &agent.id).await.unwrap();
    let outcome = &transcript
        .turns
        .iter()
        .find(|item| item.turn_sequence == turn)
        .unwrap()
        .outcome;
    if settlement_enabled {
        assert!(matches!(outcome, AgentTurnOutcome::Interrupted { .. }));
        budget.assert_settled_once(&store).await;
    } else {
        assert_eq!(outcome, &AgentTurnOutcome::Active);
        budget.assert_held(&store).await;
    }
    let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|row| matches!(
                row.kind, AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == turn
            ))
            .count(),
        usize::from(settlement_enabled),
    );
    assert_eq!(
        close_proofs.load(Ordering::SeqCst),
        usize::from(settlement_enabled)
    );
    database.drop().await.unwrap();
}
