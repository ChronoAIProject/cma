use super::*;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture as MongoFixture, LeaseTiming};
use layer2_core::sandbox::store::{PageRequest, SandboxReconciliationStore, SandboxStore};
use layer2_core::sandbox::{RuntimeBinding, SandboxHome, SandboxNativePool};
use layer3_adapter::agent_sandbox::{
    NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    ConversationChannel, ConversationUpdate, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
    RuntimeObservation,
};
use mongodb::bson::doc;
use tokio::sync::mpsc;

struct HeadroomBackend {
    inner: InMemoryHostedBackend,
    headroom: Option<usize>,
}

#[async_trait::async_trait]
impl HostedBackend for HeadroomBackend {
    fn startup_binding_headroom(&self, _: &[RuntimeHandle]) -> Option<usize> {
        self.headroom
    }
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.inner.inventory().await
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }
    async fn reclaim(&self, row: &RuntimeObservation) -> layer3_adapter::Result<()> {
        self.inner.reclaim(row).await
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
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

struct MongoTargetsFixture {
    mongo: MongoFixture,
    reconciler: SandboxReconciler,
    authority: BTreeMap<SandboxId, Sandbox>,
    inventory: Vec<RuntimeObservation>,
}

impl MongoTargetsFixture {
    async fn open() -> Self {
        let mongo = MongoFixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        mongo
            .rows
            .delete_one(doc! { "_id": mongo.ctx.resource_id() })
            .await
            .unwrap();
        let store = Arc::new(mongo.store.clone());
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let mut base = harness.create().await;
        let now = SystemTime::now();
        let handle = harness
            .adapter
            .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                1,
                sandbox_spec(&base, "test").unwrap(),
            ))
            .await
            .unwrap();
        let material = harness.credentials.issue(&base, 1, now).await.unwrap();
        base.status = SandboxStatus::Active;
        base.credential.key_generation = 1;
        base.credential.delivered = true;
        base.credential.current = Some(material.authority);
        base.runtime = Some(RuntimeBinding {
            runtime_id: handle.0,
            runtime_version: CodexSandboxSpec::default().deployment.image.uri,
            provision_generation: Some(1),
            boot_id: None,
            bound_at: rfc3339_at(now),
        });
        base.lifecycle.runtime_generation_high_water = 1;
        base.hydrate_operation_lease(None);
        base.work = SandboxWorkState::settled(rfc3339_at(now));
        base.updated_at = rfc3339_at(now);
        base.last_activity_at = rfc3339_at(now);
        base.revision = 1;
        assert!(base.lifecycle.home.is_none());
        base.validate().unwrap();
        store.create_sandbox(base.clone()).await.unwrap();
        let stored = store
            .sandbox_runtime_authority(&PageRequest {
                limit: 100,
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(stored.items, vec![base.clone()]);
        let authority = stored
            .items
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        let mut orphan = sandbox_spec(&base, "test").unwrap();
        orphan.sandbox_id = "sbx_startup_orphan".into();
        harness.adapter.provision(&orphan).await.unwrap();
        let inventory = harness.adapter.runtime_inventory().await.unwrap();
        let adapter = CodexAdapter::with_backend(
            HeadroomBackend {
                inner: harness.backend.clone(),
                headroom: Some(34),
            },
            CodexSandboxSpec::default(),
        );
        let reconciler = SandboxReconciler::new(
            store,
            Arc::new(adapter),
            Arc::new(harness.policy.clone()),
            "test".into(),
        );
        Self {
            mongo,
            reconciler,
            authority,
            inventory,
        }
    }

    async fn close(self) {
        self.mongo.drop_database().await;
    }
}

fn native(base: &Sandbox, index: usize) -> Sandbox {
    let mut sandbox = base.clone();
    sandbox.id = SandboxId(format!("sbx_native_{index}"));
    sandbox.name = format!("native-{index}");
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "storage".into(),
            capacity_gib: 4,
            template_name: String::new(),
            template_generation: String::new(),
        },
    )
    .unwrap();
    let request = NativePoolClaimRequest {
        pool: crate::sandbox::worker_tests::native_pool_tests::Pools::binding(&home.request),
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: format!("claim-{index}"),
        uid: format!("claim-uid-{index}"),
        resource_version: "1".into(),
        sandbox_name: Some(format!("member-{index}")),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.receipt = Some(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin {
            claim,
            sandbox_uid: format!("member-uid-{index}"),
            pvc_uid: format!("pvc-uid-{index}"),
        })),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: format!("home-member-{index}"),
        storage_generation: format!("pvc-uid-{index}"),
    });
    home.validate(&sandbox.id).unwrap();
    sandbox.runtime.as_mut().unwrap().runtime_id =
        format!("agent-sandbox:member-{index}:member-uid-{index}");
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.validate().unwrap();
    sandbox
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_native_shared_pool_and_repeated_local_aliases_remain_independent() {
    let fixture = MongoTargetsFixture::open().await;
    let base = fixture.authority.values().next().unwrap();
    let authority = (0..34)
        .map(|index| {
            let row = native(base, index);
            (row.id.clone(), row)
        })
        .collect();
    assert_eq!(
        fixture
            .reconciler
            .startup_binding_schedule(&authority, &[], true),
        (8, "none")
    );
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_aliases_include_suspended_handles_names_claims_and_homes() {
    let fixture = MongoTargetsFixture::open().await;
    let base = fixture.authority.values().next().unwrap();
    let first = native(base, 0);
    for mutation in 0..7 {
        let mut second = native(base, 1);
        let first_home = first.lifecycle.home.as_ref().unwrap();
        let first_receipt = first_home.receipt.as_ref().unwrap();
        let second_home = second.lifecycle.home.as_mut().unwrap();
        let receipt = second_home.receipt.as_mut().unwrap();
        match mutation {
            0 => second.lifecycle.suspended_runtime = first.runtime.clone().map(Box::new),
            // A changed UID must not hide a shared physical member name.
            1 => {
                second.runtime.as_mut().unwrap().runtime_id =
                    "agent-sandbox:member-0:different-uid".into()
            }
            2 => {
                second_home
                    .native_pool
                    .as_mut()
                    .unwrap()
                    .claim
                    .as_mut()
                    .unwrap()
                    .uid = "claim-uid-0".into()
            }
            3 => receipt.native_authority.as_mut().unwrap().claim.name = "claim-0".into(),
            4 => receipt
                .storage_reference
                .clone_from(&first_receipt.storage_reference),
            5 => receipt.native_authority.as_mut().unwrap().pvc_uid = "pvc-uid-0".into(),
            6 => second_home
                .request
                .volume_id
                .clone_from(&first_home.request.volume_id),
            _ => unreachable!(),
        }
        let authority = BTreeMap::from([
            (first.id.clone(), first.clone()),
            (second.id.clone(), second),
        ]);
        assert_eq!(
            fixture
                .reconciler
                .startup_binding_schedule(&authority, &[], true),
            (1, "overlapping_targets"),
            "case {mutation}"
        );
    }
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_ambiguous_native_authority_and_inventory_select_serial() {
    let fixture = MongoTargetsFixture::open().await;
    let base = fixture.authority.values().next().unwrap();
    for mutation in 0..4 {
        let mut row = native(base, 0);
        match mutation {
            0 => row.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:missing-uid".into(),
            1 => row.lifecycle.home = None,
            2 => row.lifecycle.home.as_mut().unwrap().receipt = None,
            3 => {
                row.lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .native_pool
                    .as_mut()
                    .unwrap()
                    .claim = None
            }
            _ => unreachable!(),
        }
        let authority = BTreeMap::from([(row.id.clone(), row)]);
        assert_eq!(
            fixture
                .reconciler
                .startup_binding_schedule(&authority, &[], true),
            (1, "ambiguous_targets")
        );
    }
    let mut inventory = fixture.inventory.clone();
    inventory.extend(fixture.inventory.clone());
    assert_eq!(
        fixture
            .reconciler
            .startup_binding_schedule(&fixture.authority, &inventory, true),
        (1, "ambiguous_targets")
    );
    fixture.close().await;
}
