use super::*;
use crate::sandbox::reconciliation::SandboxReconciler;
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
use layer2_core::sandbox::{AgentLogKind, RuntimeBinding, SandboxHome};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    ConversationChannel, ConversationUpdate, HomeVolumeReceipt, HomeVolumeScope,
    RuntimeObservation, RuntimeProvisionRequest,
};
use tokio::sync::mpsc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn future_durable_timestamp_holds_provider_loss_for_a_fair_retry() {
    run_boundary_case(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn newer_agent_after_pending_snapshot_holds_provider_loss() {
    run_boundary_case(false).await;
}

async fn run_boundary_case(future_durable: bool) {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let mut active = harness.create().await;
    let mut home = SandboxHome::reserve(&active.id, home_tests::home_policy()).unwrap();
    home.request.scope =
        Some(HomeVolumeScope::from_authority("fixture-storage", &["reconciliation"]).unwrap());
    home.bind(HomeVolumeReceipt {
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-reconciliation-home".into(),
        storage_generation: "fixture-generation".into(),
        native_authority: None,
    })
    .unwrap();
    let volumes = Arc::new(super::funding_tests::mongo::FundingHome(
        home.attachment().unwrap(),
    ));
    active.lifecycle.home = Some(Box::new(home));
    let provisioner =
        CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
            .with_home_volumes(volumes.clone());
    let handle = provisioner
        .provision_runtime(&RuntimeProvisionRequest::new(
            1,
            sandbox_spec(&active, "test").unwrap(),
        ))
        .await
        .unwrap();
    let at = rfc3339_at(SystemTime::now());
    active.runtime = Some(RuntimeBinding {
        runtime_id: handle.0.clone(),
        runtime_version: runtime_image(),
        boot_id: Some(provisioner.runtime_status(&handle).await.unwrap().boot_id),
        provision_generation: Some(1),
        bound_at: at.clone(),
    });
    active.lifecycle.runtime_generation_high_water = 1;
    active.work.settle(at.clone());
    active.status = SandboxStatus::Active;
    active.updated_at = at;
    active.validate().unwrap();
    assert_eq!(active.revision, 1);
    store.create_sandbox(active.clone()).await.unwrap();
    if !future_durable {
        let after_durable = stamp_time(&active.updated_at) + Duration::from_millis(10);
        if let Ok(delay) = after_durable.duration_since(SystemTime::now()) {
            tokio::time::sleep(delay).await;
        }
    }
    let opened_at = SystemTime::now();
    let mut agent = lifecycle_queue_tests::ready_agent(&active, opened_at);
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    store.create_agent(agent.clone()).await.unwrap();
    let opened = store
        .append_agent_log(
            &agent.id,
            rfc3339_at(opened_at),
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        )
        .await
        .unwrap();
    assert_eq!(opened.seq, 1);
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    if future_durable {
        let revision = active.revision;
        active.revision += 1;
        active.updated_at = rfc3339_at(SystemTime::now() + Duration::from_secs(30));
        active.validate().unwrap();
        store.save_sandbox(revision, active.clone()).await.unwrap();
    }
    let pending_observations = Arc::new(Mutex::new(Vec::new()));
    let backend = BoundaryProbe {
        inner: harness.backend.clone(),
        store: store.clone(),
        expected_runtime: handle,
        agent_to_advance: (!future_durable).then(|| agent.clone()),
        pending_observations: pending_observations.clone(),
    };
    let adapter = Arc::new(
        CodexAdapter::with_backend(backend, CodexSandboxSpec::default()).with_home_volumes(volumes),
    );
    SandboxReconciler::new(
        store.clone(),
        adapter,
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(SystemTime::now())
    .await
    .unwrap();
    let readback = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let current = readback.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(current.status, SandboxStatus::Active);
    assert_eq!(current.runtime, active.runtime);
    let final_pending = {
        let observations = pending_observations.lock().unwrap();
        assert!(observations.len() >= 2, "expected the final Pending read");
        *observations.last().unwrap()
    };
    let observed_agent = readback.get_agent(&agent.id).await.unwrap().unwrap();
    if future_durable {
        assert_eq!(current.updated_at, active.updated_at);
        assert!(
            stamp_time(&current.updated_at) > final_pending,
            "durable parent timestamp must follow the final Pending observation"
        );
        assert_eq!(observed_agent.revision, agent.revision);
        assert_eq!(observed_agent.conversation.last_seq, opened.seq);
    } else {
        assert_eq!(observed_agent.revision, agent.revision + 1);
        assert_eq!(observed_agent.conversation.last_seq, opened.seq + 1);
    }
    database.drop().await.unwrap();
}

struct BoundaryProbe {
    inner: InMemoryHostedBackend,
    store: Arc<MongoSandboxStore>,
    expected_runtime: RuntimeHandle,
    agent_to_advance: Option<layer2_core::sandbox::Agent>,
    pending_observations: Arc<Mutex<Vec<SystemTime>>>,
}

#[async_trait::async_trait]
impl HostedBackend for BoundaryProbe {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        let mut snapshot = self.inner.inventory().await?;
        let [observed] = snapshot.as_mut_slice() else {
            panic!("expected one runtime in the provider inventory");
        };
        assert_eq!(observed.handle, self.expected_runtime);
        observed.lifecycle.state = "pending".into();
        let nth = {
            let mut observations = self.pending_observations.lock().unwrap();
            observations.push(SystemTime::now());
            observations.len()
        };
        if let Some(agent) = self.agent_to_advance.as_ref().filter(|_| nth == 2) {
            tokio::time::sleep(Duration::from_millis(1_100)).await;
            let mut newer = agent.clone();
            newer.revision += 1;
            newer.updated_at = rfc3339_at(SystemTime::now());
            self.store
                .save_agent(agent.revision, newer.clone())
                .await
                .unwrap();
            let entry = self
                .store
                .append_agent_log(
                    &newer.id,
                    newer.updated_at,
                    AgentLogKind::OwnerMessage {
                        content: "input arrived during the pending observation".into(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(entry.seq, agent.conversation.last_seq + 1);
        }
        Ok(snapshot)
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }

    async fn reclaim(&self, observation: &RuntimeObservation) -> layer3_adapter::Result<()> {
        self.inner.reclaim(observation).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: layer3_adapter::wire::RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        authority_fence: u64,
        conversation: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
                cwd,
                settings,
                updates,
            )
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}
