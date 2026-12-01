use super::*;
use crate::agent_manager::relay::tests::Instance;
use layer2_core::sandbox::{Agent, AgentStatus};

pub(super) fn workers_with_renewal(
    harness: &Harness,
    instances: &[Instance],
    renewable: bool,
) -> Vec<(Arc<SandboxWorker>, Arc<LiveAgentRegistry>)> {
    instances
        .iter()
        .enumerate()
        .map(|(index, instance)| {
            let registry = Arc::new(LiveAgentRegistry::default());
            registry.install_ownership(instance.coordinator.clone());
            let worker = SandboxWorker::new(
                SandboxWorkerDependencies {
                    store: harness.store.clone(),
                    adapter: harness.adapter.clone(),
                    credentials: harness.credentials.clone(),
                    workspaces: Arc::new(WorkspaceRecorder {
                        actions: harness.actions.clone(),
                    }),
                    agents: Arc::new(AgentStopRecorder {
                        actions: harness.actions.clone(),
                    }),
                    registry: registry.clone(),
                    updates: DurableAgentUpdateRecorder::new(harness.store.clone()),
                    operations: AgentOperationService::new(harness.store.clone(), registry.clone()),
                },
                SandboxWorkerConfig::new(
                    format!("replica-{index}"),
                    "test",
                    runtime_image(),
                    harness.policy.clone(),
                )
                .with_replicas(renewable),
            );
            (worker, registry)
        })
        .collect()
}

#[tokio::test]
async fn unchanged_retained_dispatch_replays_and_only_acknowledges_its_original_tombstones() {
    let original = SandboxWorker::retained_reopen_agent_fixture().await;
    SandboxWorker::verify_retained_batch_retry_fixture(&original, false).await;
}

mod b3b_mongo_contracts {
    use super::super::checkpoint_maintenance_tests::verify_offline_export_in_mongo;
    use mongodb::Client;

    async fn database(case: &str) -> (Client, String) {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must name a disposable replica set");
        let client = Client::with_uri_str(uri)
            .await
            .expect("parse Mongo fixture URI");
        let database = format!("b3b_{case}_{}", mongodb::bson::oid::ObjectId::new());
        (client, database)
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_offline_snapshot_export_keeps_receipt_and_deletion_proof() {
        let (client, database) = database("export").await;
        verify_offline_export_in_mongo(&client, &database).await;
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_snapshot_archive_retries_and_preserves_read_only_history() {
        let (client, database) = database("archive_retry").await;
        let store = crate::store::MongoCheckpointObjectStore::open(&client, &database)
            .await
            .unwrap();
        store.verify_export_retry_fixture().await;
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_snapshot_export_reuses_one_archive_with_a_receipt_per_claim() {
        let (client, database) = database("archive_reuse").await;
        let store = crate::store::MongoCheckpointObjectStore::open(&client, &database)
            .await
            .unwrap();
        store.verify_shared_archive_receipts().await;
        client.database(&database).drop().await.unwrap();
    }
}

impl SandboxWorker {
    pub(in crate::sandbox) async fn retained_reopen_agent_fixture() -> Agent {
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let sandbox = harness.create().await;
        let mut agent = lifecycle_queue_tests::ready_agent(&sandbox, start_time(&sandbox));
        agent.status = AgentStatus::Paused;
        agent.conversation.last_seq = 33;
        agent
    }
}
