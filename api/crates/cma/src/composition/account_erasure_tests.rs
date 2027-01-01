//! The erasure worker is composed from configuration alone and runs on native Mongo.
use super::*;
use layer2_core::SubjectId;
use std::time::Instant;

/// No runtime effect is reachable from an owner with no Sandbox.
struct NoRuntime;

#[async_trait::async_trait]
impl layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for NoRuntime {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        panic!("erasure never reads runtime capabilities")
    }
    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
        panic!("erasure never provisions")
    }
    async fn reconnect_agent(
        &self,
        _: &layer3_adapter::RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("erasure never reconnects an Agent")
    }
    async fn resources(
        &self,
        _: &layer3_adapter::RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("erasure never reads resources")
    }
    async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("erasure never tears down a handle")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_worker_runs_whenever_account_deletion_is_enabled_and_stops_on_shutdown() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for enabled in [false, true] {
        // Single-replica configuration: renewable work is off in both arms.
        let config = crate::config::configured_fixture(&[(
            "CHRONO_ACCOUNT_DELETION_ENABLED",
            if enabled { "true" } else { "false" },
        )])
        .unwrap();
        assert!(config.agent_manager_replicas.is_none());
        let name = format!("erasure_compose_{}", uuid::Uuid::new_v4().simple());
        let stores = MongoStores::open(
            client.clone(),
            &name,
            &config.deployment_id,
            &config.auth_encryption_key,
            config.activity_retention,
            Arc::new(crate::store::RetiredCheckpointStorage),
            (&config.runtime.sandbox_image, None),
        )
        .await
        .unwrap();
        let requested = stores
            .account_deletions
            .request(
                &SubjectId::new("owner"),
                "compose",
                &layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        let composed = compose(
            &config,
            &stores,
            Arc::new(NoRuntime),
            None,
            None,
            "replica-a",
        )
        .unwrap();
        assert_eq!(composed.is_some(), enabled);
        let current = || async {
            stores
                .account_deletions
                .get(&requested.id)
                .await
                .unwrap()
                .unwrap()
        };
        match composed {
            None => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let untouched = current().await;
                assert_eq!(untouched.revision, requested.revision);
                assert!(untouched.work.lease.is_none());
            }
            Some(worker) => {
                let (stop, signal) = watch::channel(false);
                let handle = worker.spawn(signal);
                let deadline = Instant::now() + Duration::from_secs(30);
                // The worker claims the due receipt and runs its first step.
                while current().await.step == layer2_core::account_deletion::ErasureStep::Inventory
                {
                    assert!(Instant::now() < deadline, "the composed worker never ran");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                stop.send(true).unwrap();
                tokio::time::timeout(Duration::from_secs(10), handle)
                    .await
                    .expect("the worker stops on shutdown")
                    .unwrap();
            }
        }
        client.database(&name).drop().await.unwrap();
    }
}
