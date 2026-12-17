//! Two-AM disposable MongoDB + native warm-pool test environment using real `ProviderHostedControlTransport`.
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::profiles::{
    AgentProvider, ModelAccess, SandboxProfileContent, WorkspaceLocation, WorkspaceProfileContent,
};
use layer2_core::sandbox::{ProvisioningExecution, WarmSandbox, WarmSandboxState};
use layer2_core::{now_rfc3339, rfc3339_at};
use layer3_adapter::agent_sandbox::{
    AgentSandboxClient, AgentSandboxConfig, NativeHomeVolumes, NativePoolSpec,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::{
    AgentSandboxBackend, HostedDeployment, NativeRuntimeTransport, ProviderHostedControlTransport,
};
use layer3_adapter::wire::v4::OpenAgentCompleteReceipt;
use layer3_adapter::{
    AgentSlot, ConversationId, HomeVolumeMode, HomeVolumePolicy, PreparedAgentStatusRequest,
};
use mongodb::bson::{doc, Document};
use mongodb::options::{CollectionOptions, ReadConcern, WriteConcern};
use mongodb::{Client, Collection};

use crate::sandbox::native_prepared::PreparedReservationRunner;
use crate::store::native_prepared::{NativePreparedClaim, NativePreparedPlan, ReadyProofRequest};
use crate::store::MongoSandboxStore;

use super::k8s_api::{K8sEndpoint, NativePoolApi};
use super::runtime_process::RealRuntimeProcess;
use super::transport::{ObservingAdapter, SupervisorProxy};

const NATIVE_PREPARED_COLLECTION: &str = "native_prepared_sandboxes";
pub(super) const CLUSTER_API_AUTHORITY: &str = "fixture";

pub(super) struct AmInstance {
    pub store: Arc<MongoSandboxStore>,
    pub proxy: Arc<SupervisorProxy>,
    pub provider_transport: Arc<ProviderHostedControlTransport>,
    pub adapter: Arc<ObservingAdapter>,
    pub worker: PreparedReservationRunner,
    pub(super) k8s_endpoint: K8sEndpoint,
}

pub(super) struct ColdAmEnv {
    pub(super) client_a: Client,
    pub(super) db_name: String,
    pub collection: Collection<Document>,
    pub api: NativePoolApi,
    pub deployment: HostedDeployment,
    pub am_a: AmInstance,
    pub am_b: AmInstance,
}

impl ColdAmEnv {
    pub(super) async fn start() -> Self {
        Self::start_with_legacy_pool(true).await
    }

    pub(super) async fn start_with_legacy_pool(legacy: bool) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set");
        let db_name = format!("cma_p03_takeover_{}", uuid::Uuid::new_v4().simple());
        let client_a = Client::with_uri_str(&uri).await.unwrap();
        let client_b = Client::with_uri_str(&uri).await.unwrap();
        let store_a = Arc::new(MongoSandboxStore::open(&client_a, &db_name).await.unwrap());
        let store_b = Arc::new(MongoSandboxStore::open(&client_b, &db_name).await.unwrap());
        let collection = client_a
            .database(&db_name)
            .collection_with_options::<Document>(
                NATIVE_PREPARED_COLLECTION,
                CollectionOptions::builder()
                    .read_concern(ReadConcern::majority())
                    .write_concern(WriteConcern::majority())
                    .build(),
            );

        let api = NativePoolApi::new().await;
        let deployment = fixture_deployment();
        let store_a = if legacy {
            store_a
        } else {
            Arc::new(store_a.as_ref().clone().with_released_runtime(Arc::new(
                layer3_adapter::PinnedReleasedRuntime::new(deployment.image.uri.clone(), None),
            )))
        };
        let am_a = build_am(store_a, &api, &deployment).await;
        let am_b = build_am(store_b, &api, &deployment).await;

        if legacy {
            let pool_client =
                AgentSandboxClient::new(api.kube_client(), k8s_config(), CLUSTER_API_AUTHORITY)
                    .unwrap();
            pool_client
                .warm_pools()
                .configure(
                    &NativePoolSpec {
                        cold_canary: false,
                        generation: 0,
                        image: deployment.image.clone(),
                        cpu_millis: 1000,
                        memory_mib: 2048,
                        home: home_policy(),
                    },
                    1,
                )
                .await
                .unwrap();
        }

        Self {
            client_a,
            db_name,
            collection,
            api,
            deployment,
            am_a,
            am_b,
        }
    }

    pub(super) fn runtime_process(&self) -> Arc<RealRuntimeProcess> {
        self.api
            .runtime
            .lock()
            .unwrap()
            .clone()
            .expect("layer4-runtime must be spawned")
    }

    pub(super) async fn prepare_to_ready(
        &self,
    ) -> (WarmSandbox, OpenAgentCompleteReceipt, Document) {
        let plan = native_plan(&self.deployment.image.uri);
        self.am_a
            .store
            .reconcile_native_prepared_target(Some(&plan), 1, &now_rfc3339())
            .await
            .unwrap();
        for _ in 0..20 {
            let claim = self
                .am_a
                .store
                .claim_native_prepared_work_for(&now_rfc3339(), &after(60), [true, false])
                .await
                .unwrap()
                .expect("expected claimable native preparation step");
            Box::pin(self.am_a.worker.run_claim(&self.am_a.store, claim))
                .await
                .unwrap();
            let doc = self.only_doc().await;
            let state = doc.get_str("state").unwrap();
            assert_ne!(
                state, "retiring",
                "reservation unexpectedly entered retiring during prepare_to_ready: {doc:?}"
            );
            if state == "ready" {
                let record = payload_from_doc(&doc);
                let open_receipt = self
                    .am_a
                    .proxy
                    .telemetry
                    .open_receipts
                    .lock()
                    .unwrap()
                    .last()
                    .cloned()
                    .expect("expected accepted open_agent_complete receipt");
                return (record, open_receipt, doc);
            }
            let id = doc.get_str("_id").unwrap();
            self.make_due(id).await;
        }
        panic!("reservation did not reach Ready");
    }

    pub(super) async fn only_doc(&self) -> Document {
        self.collection
            .find_one(doc! {"kind": "reservation"})
            .await
            .unwrap()
            .expect("reservation row must exist")
    }

    pub(super) async fn majority_doc(&self, id: &str) -> Document {
        self.collection
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .expect("reservation row must exist")
    }

    pub(super) async fn make_due(&self, id: &str) {
        let past = rfc3339_at(SystemTime::now() - Duration::from_secs(120));
        self.collection
            .update_one(doc! {"_id": id}, doc! {"$set": {"check_after": past}})
            .await
            .unwrap();
    }

    pub(super) async fn expire_claim_lease(
        &self,
        id: &str,
        expected_revision: i64,
        expected_token: &Document,
    ) {
        let past = rfc3339_at(SystemTime::now() - Duration::from_secs(120));
        let res = self
            .collection
            .update_one(
                doc! {
                    "_id": id,
                    "revision": expected_revision,
                    "lease_token": expected_token,
                },
                doc! {"$set": {"lease_until": &past}},
            )
            .await
            .unwrap();
        assert_eq!(
            res.matched_count, 1,
            "conditional lease expiry must match the exact active claim"
        );
    }

    pub(super) async fn claim_ready(
        &self,
        am: &AmInstance,
        sandbox_id: &str,
    ) -> NativePreparedClaim {
        let row = self.majority_doc(sandbox_id).await;
        let expected = ReadyProofRequest {
            id: layer2_core::SandboxId(sandbox_id.to_owned()),
            revision: u64::try_from(row.get_i64("revision").unwrap()).unwrap(),
        };
        let claim = am
            .store
            .claim_prepared_ready_health(&now_rfc3339(), &after(60), &expected)
            .await
            .unwrap()
            .expect("expected due Ready reservation claim");
        assert_eq!(claim.record.state, WarmSandboxState::Ready);
        claim
    }

    pub(super) async fn cleanup(&self) {
        let _ = self.client_a.database(&self.db_name).drop().await;
    }
}

pub(super) fn payload_from_doc(doc: &Document) -> WarmSandbox {
    mongodb::bson::deserialize_from_bson(
        doc.get_document("record")
            .unwrap()
            .get("payload")
            .unwrap()
            .clone(),
    )
    .unwrap()
}

async fn build_am(
    store: Arc<MongoSandboxStore>,
    api: &NativePoolApi,
    deployment: &HostedDeployment,
) -> AmInstance {
    let proxy =
        Arc::new(SupervisorProxy::start(Arc::clone(&api.runtime), Arc::clone(&api.state)).await);
    let k8s_endpoint = api.spawn_endpoint(proxy.address).await;
    let client = AgentSandboxClient::new(
        k8s_endpoint.kube_client(),
        k8s_config(),
        CLUSTER_API_AUTHORITY,
    )
    .unwrap();
    let homes = Arc::new(
        NativeHomeVolumes::new(
            k8s_endpoint.kube_client(),
            k8s_config(),
            CLUSTER_API_AUTHORITY,
        )
        .unwrap(),
    );
    let provider_transport = Arc::new(
        ProviderHostedControlTransport::for_agent_sandbox_with_transport(
            client.clone(),
            NativeRuntimeTransport::KubernetesPortforward,
        )
        .unwrap(),
    );
    let backend = Arc::new(AgentSandboxBackend::new(client, provider_transport.clone()));
    let codex = Arc::new(
        CodexAdapter::new(
            backend,
            CodexSandboxSpec {
                deployment: deployment.clone(),
                ..Default::default()
            },
        )
        .with_home_volumes(homes),
    );
    let adapter = Arc::new(ObservingAdapter::new(codex));
    let worker = PreparedReservationRunner::new(adapter.clone(), "test");
    AmInstance {
        store,
        proxy,
        provider_transport,
        adapter,
        worker,
        k8s_endpoint,
    }
}

pub(super) fn k8s_config() -> AgentSandboxConfig {
    AgentSandboxConfig {
        namespace: "cma-test".into(),
        deployment: "test".into(),
        runtime_class: None,
        service_account: "cma-runtime".into(),
        image_pull_secrets: Vec::new(),
        template_network_policy: None,
        template_fs_group_change_policy: None,
        native_claim_guard_enabled: false,
        native_resume_placement_enabled: false,
        runtime_startup_breaker_enabled: false,
        control_key: "fixture".repeat(8),
    }
}

pub(super) fn home_policy() -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "cma-home".into(),
        capacity_gib: 4,
        template_name: String::new(),
        template_generation: String::new(),
    }
}

fn fixture_deployment() -> HostedDeployment {
    let mut deployment = HostedDeployment::default();
    deployment.image.uri = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    deployment.image.labels.insert(
        layer3_adapter::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
        "1".into(),
    );
    deployment.image.labels.insert(
        layer3_adapter::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
        "2".into(),
    );
    deployment
}

pub(super) fn native_plan(image_uri: &str) -> NativePreparedPlan {
    NativePreparedPlan::new(
        SandboxProfileContent {
            runtime_image: None,
            cpu_millis: 1000,
            memory_mib: 2048,
            service_scopes: vec![],
            agent_provider: AgentProvider::Codex,
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 16,
            max_agents_per_workspace: 16,
            workspace_profiles: vec![],
            software_install_commands: vec![],
            environment_variables: vec![],
        },
        WorkspaceProfileContent {
            name: "workspace".into(),
            location: WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
            setup_commands: vec![],
            agent_profiles: vec![],
        },
        crate::agent_lifecycle::prepared_default_agent_profile().unwrap(),
        vec![],
        image_uri.to_owned(),
        ProvisioningExecution::default(),
        home_policy(),
    )
    .unwrap()
}

fn after(seconds: u64) -> String {
    rfc3339_at(SystemTime::now() + Duration::from_secs(seconds))
}

pub(super) fn run_in_fixture_thread<F, Fut>(name: &str, body: F)
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()>,
{
    std::thread::Builder::new()
        .name(name.into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(body());
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

pub(super) fn expected_status_request(
    record: &WarmSandbox,
    open_rt_op_id: &str,
    authority_fence: u64,
) -> PreparedAgentStatusRequest {
    let runtime = record.runtime.as_ref().unwrap();
    let home_identity = record
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    let workspace = &record.workspaces[0];
    let agent = &workspace.agents[0];
    PreparedAgentStatusRequest {
        sandbox_id: record.id.as_str().to_owned(),
        generation: 1,
        home_identity,
        boot_id: runtime.boot_id.as_deref().unwrap().to_owned(),
        workspace_id: workspace.id.to_string(),
        slot: AgentSlot::new(agent.id.as_str()),
        open_rt_op_id: open_rt_op_id.to_owned(),
        conversation_id: ConversationId::new(agent.conversation_id.as_deref().unwrap()),
        authority_fence,
    }
}
