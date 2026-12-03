use std::sync::atomic::{AtomicUsize, Ordering};

use layer2_core::agent_ownership::WorkScope;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::agent_sandbox::{
    AgentSandboxClient, AgentSandboxConfig, NativePoolClaim, NativePoolClaimRequest,
    NativePoolControl, NativePoolSpec,
};
use layer3_adapter::create_allocation::with_allocation_dispatch;
use layer3_adapter::hosted::{
    AgentSandboxBackend, HostedControlTransport, HostedDeployment, HostedMutation,
    HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeRequest, RuntimeProvisionRequest};
use serde_json::json;
use tokio::sync::Notify;

use super::super::native_suspension_tests::{
    api::{Api, ApiState},
    runtime_image,
};
use super::super::runtime_attachment_tests::fenced_rollback::routing;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::SandboxOperationAuthority;
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::store::{
    native_pool_admission::{MongoNativePoolAdmission, COLD_CREATE_LEASE},
    MongoSandboxStore,
};

const SANDBOXES: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";
const POD: &str = "/api/v1/namespaces/cma-test/pods/expiry-fixture-pod";

pub(super) struct Provider {
    api: Api,
    client: AgentSandboxClient,
    request: ProviderSandboxRequest,
    transport: Arc<Transport>,
    pub handle: RuntimeHandle,
    pub image: String,
    pub adapter: Arc<CodexAdapter>,
}

impl Provider {
    pub(super) async fn new(
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &Sandbox,
        attachment: Option<HomeVolumeAttachment>,
    ) -> Self {
        let api = Api::new().await;
        let client = AgentSandboxClient::new(
            api.client.clone(),
            AgentSandboxConfig {
                namespace: "cma-test".into(),
                deployment: "test".into(),
                runtime_class: None,
                service_account: "fixture-runtime".into(),
                image_pull_secrets: Vec::new(),
                template_network_policy: None,
                template_fs_group_change_policy: None,
                native_claim_guard_enabled: false,
                native_resume_placement_enabled: false,
                runtime_startup_breaker_enabled: false,
                control_key: "fixture".repeat(8),
            },
            "fixture",
        )
        .unwrap();
        if let Some(attachment) = &attachment {
            let home = &attachment.request;
            let receipt = &attachment.receipt;
            api.state.lock().unwrap().rows.insert(
                format!(
                    "/api/v1/namespaces/cma-test/persistentvolumeclaims/{}",
                    receipt.storage_reference
                ),
                json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{
                    "namespace":"cma-test","name":receipt.storage_reference,"uid":receipt.storage_generation,
                    "labels":{"cma/home-managed-by":"test"},
                    "annotations":{
                        "cma/home-allocation":serde_json::to_string(home).unwrap(),
                        "cma/home-request-sha256":home.computed_sha256()
                    }
                }}),
            );
        }
        let image = runtime_image();
        let mut deployment = HostedDeployment::default();
        deployment.image.uri = image.clone();
        let mut spec = crate::sandbox::runtime_mapping::sandbox_spec(parent, "test").unwrap();
        spec.runtime_image = Some(image.clone());
        let request = deployment
            .render_request(
                &RuntimeProvisionRequest::new(ctx.runtime_generation, spec)
                    .with_native_allocation_key(DeterministicKeyTree::runtime_allocation_name(
                        ctx.sandbox_id.as_str(),
                    )),
            )
            .unwrap();
        let (allocation, journal) = store.create_allocation_journal(ctx).unwrap();
        let handle = with_allocation_dispatch(allocation, journal, client.create(&request))
            .await
            .unwrap();
        let parts: Vec<_> = handle.as_str().split(':').collect();
        let ["agent-sandbox", name, uid] = parts.as_slice() else {
            panic!("unexpected provider runtime handle {handle:?}");
        };
        let mut state = api.state.lock().unwrap();
        state.rows.insert(
            POD.into(),
            json!({"apiVersion":"v1","kind":"Pod","metadata":{
                "namespace":"cma-test","name":"expiry-fixture-pod","uid":"fixture-pod",
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "name":name,"uid":uid,"controller":true}]
            }}),
        );
        state.before_delete = Some(Box::new(|| Box::pin(async {})));
        drop(state);
        let transport = Arc::new(Transport {
            bootstrap: AtomicUsize::new(0),
            credentials: AtomicUsize::new(0),
            retires: AtomicUsize::new(0),
            original: handle.clone(),
            provider: api.state.clone(),
        });
        let adapter = CodexAdapter::with_backend(
            AgentSandboxBackend::new(client.clone(), transport.clone()),
            CodexSandboxSpec {
                deployment,
                ..Default::default()
            },
        );
        let adapter = match attachment {
            Some(attachment) => adapter.with_home_volumes(Arc::new(
                super::super::funding_tests::mongo::FundingHome(attachment),
            )),
            None => adapter,
        };
        let adapter = Arc::new(adapter);
        Self {
            api,
            client,
            request,
            transport,
            handle,
            image,
            adapter,
        }
    }

    pub(super) async fn native_claim_request(
        &self,
        home: &HomeVolumeRequest,
        generation: u64,
    ) -> NativePoolClaimRequest {
        let pool = self
            .client
            .warm_pools()
            .configure(
                &NativePoolSpec {
                    cold_canary: false,
                    image: layer3_adapter::RuntimeImage {
                        uri: self.image.clone(),
                        labels: [
                            (
                                layer3_adapter::RUNTIME_CONTRACT_LABEL.into(),
                                layer3_adapter::RUNTIME_CONTRACT_VERSION.into(),
                            ),
                            (
                                layer3_adapter::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
                                "1".into(),
                            ),
                        ]
                        .into(),
                    },
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    home: home.policy.clone(),
                },
                0,
            )
            .await
            .unwrap()
            .binding;
        NativePoolClaimRequest {
            pool,
            home: home.clone(),
            runtime_generation: generation,
        }
    }

    pub(super) async fn start_held_claim(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        request: NativePoolClaimRequest,
    ) -> HeldClaim {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        self.api.state.lock().unwrap().before_refused_claim = Some(Box::new({
            let entered = entered.clone();
            let release = release.clone();
            move || {
                let entered = entered.clone();
                let release = release.clone();
                Box::pin(async move {
                    entered.notify_one();
                    release.notified().await;
                })
            }
        }));
        let admission =
            MongoNativePoolAdmission::for_sandbox_store(store, "fixture", "cma-test", "test")
                .unwrap();
        let client = self
            .client
            .clone()
            .with_native_pool_admission(Arc::new(admission));
        let (allocation, journal) = store.create_allocation_journal(ctx).unwrap();
        let ctx = ctx.clone();
        let mut task = tokio::spawn(COLD_CREATE_LEASE.scope(ctx, async move {
            let key = allocation.allocation_id.clone();
            with_allocation_dispatch(
                allocation,
                journal,
                NativePoolControl::claim_named(client.warm_pools(), &request, &key),
            )
            .await
        }));
        tokio::select! {
            biased;
            finished = &mut task => panic!("Claim finished before its provider barrier: {finished:?}"),
            result = tokio::time::timeout(Duration::from_secs(5), entered.notified()) => {
                result.expect("Claim POST did not reach its provider barrier");
            }
        }
        HeldClaim { release, task }
    }

    pub(super) async fn assert_late_create_closed(
        &self,
        original: &OperationContext,
        store: &MongoSandboxStore,
    ) {
        let (allocation, journal) = store.create_allocation_journal(original).unwrap();
        let result =
            with_allocation_dispatch(allocation, journal, self.client.create(&self.request)).await;
        assert!(
            matches!(result, Err(layer3_adapter::AdapterError::Rejected(message))
            if message.contains("dispatch is closed"))
        );
        assert_eq!(
            self.api
                .state
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|(method, path)| method == "POST" && path == SANDBOXES)
                .count(),
            1
        );
    }

    pub(super) async fn restart_worker(
        &self,
        harness: &Harness,
        database: &mongodb::Database,
        store: Arc<MongoSandboxStore>,
        ctx: OperationContext,
    ) -> (Arc<SandboxWorker>, DispatchRouting) {
        let fixture = Fixture {
            client: database.client().clone(),
            store: store.as_ref().clone(),
            rows: database.collection("sandboxes"),
            ctx,
            now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
        };
        let member = &fixture.ctx.lease.owner_member;
        let (_, dispatch) = routing(&fixture, member);
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let worker = SandboxWorker::new(
            harness.worker_dependencies(
                store.clone(),
                self.adapter.clone(),
                harness.credentials.clone(),
            ),
            SandboxWorkerConfig::new(member, "test", self.image.clone(), harness.policy.clone()),
        );
        worker
            .install_scoped_operations(
                store.clone(),
                NoReceiver,
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&worker),
                    store: store.clone(),
                    managed_credentials: None,
                    credential_store: custody.clone(),
                    image_update: NativeImageUpdate::new(
                        store,
                        self.adapter.clone(),
                        Arc::new(NoopFundingAdapter),
                        harness.credentials.clone(),
                        custody,
                        "test".into(),
                    ),
                },
            )
            .unwrap();
        (worker, dispatch)
    }

    pub(super) fn assert_one_claim_post(&self) {
        let state = self.api.state.lock().unwrap();
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|(method, path)| method == "POST" && path.ends_with("/sandboxclaims"))
                .count(),
            1
        );
        assert!(state
            .rows
            .keys()
            .all(|path| !path.contains("/sandboxclaims/")));
    }

    pub(super) fn assert_no_bootstrap_or_credential_delivery(&self) {
        assert_eq!(self.transport.bootstrap.load(Ordering::Relaxed), 0);
        assert_eq!(self.transport.credentials.load(Ordering::Relaxed), 0);
        assert!(self.api.state.lock().unwrap().assignments.is_empty());
    }

    pub(super) fn assert_surviving_pod_and_one_delete(&self) {
        assert_eq!(self.transport.retires.load(Ordering::Relaxed), 0);
        assert!(self.api.state.lock().unwrap().rows.contains_key(POD));
        self.assert_controller_absent_and_one_delete();
    }

    pub(super) fn remove_owned_pod(&self) {
        assert!(self.api.state.lock().unwrap().rows.remove(POD).is_some());
    }

    pub(super) fn assert_absent_and_one_delete(&self, was_bound: bool) {
        assert_eq!(
            self.transport.retires.load(Ordering::Relaxed),
            usize::from(was_bound)
        );
        assert!(!self.api.state.lock().unwrap().rows.contains_key(POD));
        self.assert_controller_absent_and_one_delete();
    }

    fn assert_controller_absent_and_one_delete(&self) {
        let state = self.api.state.lock().unwrap();
        assert!(state.rows.keys().all(|path| !path.starts_with(SANDBOXES)));
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|(method, path)| method == "DELETE" && path.starts_with(SANDBOXES))
                .count(),
            1
        );
    }
}

pub(super) struct HeldClaim {
    release: Arc<Notify>,
    task: tokio::task::JoinHandle<layer3_adapter::Result<NativePoolClaim>>,
}

impl HeldClaim {
    pub(super) async fn finish(self) {
        self.release.notify_one();
        assert!(matches!(
            self.task.await.unwrap(),
            Err(layer3_adapter::AdapterError::Rejected(_))
        ));
    }
}

struct Transport {
    bootstrap: AtomicUsize,
    credentials: AtomicUsize,
    retires: AtomicUsize,
    original: RuntimeHandle,
    provider: Arc<Mutex<ApiState>>,
}

#[async_trait::async_trait]
impl HostedControlTransport for Transport {
    async fn exchange(
        &self,
        _: &RuntimeHandle,
        _: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        panic!("expiry rollback must not open a runtime exchange");
    }

    async fn exchange_mutation(
        &self,
        _: &RuntimeHandle,
        mutation: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        match mutation {
            HostedMutation::Bootstrap(_) | HostedMutation::BootstrapPrepared(_) => {
                self.bootstrap.fetch_add(1, Ordering::Relaxed);
                self.credentials.fetch_add(1, Ordering::Relaxed);
            }
            HostedMutation::RotateCredential(_) => {
                self.credentials.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }
        panic!("expiry rollback must not issue a runtime mutation");
    }

    async fn retire(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        assert_eq!(handle, &self.original);
        let provider = self.provider.lock().unwrap();
        assert!(!provider.rows.contains_key(POD));
        assert!(provider
            .rows
            .keys()
            .all(|path| !path.starts_with(SANDBOXES)));
        self.retires.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

struct NoReceiver;

#[async_trait::async_trait]
impl SandboxReceiverCustody for NoReceiver {
    async fn confirm_operation(
        &self,
        _: &WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        panic!("persisted provider rollback must not request a live receiver");
    }
}
