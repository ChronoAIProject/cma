use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{
    DurableSandboxReceiverCustody, MongoOperationGrant, SandboxEpochReceiver,
};
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{SandboxCredentialSource, SandboxStatus};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
};
use layer3_adapter::{HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope};
use std::sync::Mutex;

const IMAGE: &str = "registry.example/runtime@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Home {
    scope: HomeVolumeScope,
    attachment: Mutex<Option<HomeVolumeAttachment>>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for Home {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        Some(self.scope.clone())
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(self.attachment.lock().unwrap().iter().cloned().collect())
    }

    async fn prepare(
        &self,
        request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        assert_eq!(request.scope.as_ref(), Some(&self.scope));
        let receipt = HomeVolumeReceipt {
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-home-generation".into(),
            native_authority: None,
        };
        receipt.validate_for(request)?;
        let mut stored = self.attachment.lock().unwrap();
        assert!(stored.is_none());
        *stored = Some(HomeVolumeAttachment {
            request: request.clone(),
            receipt: receipt.clone(),
        });
        Ok(receipt)
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(self.attachment.lock().unwrap().as_ref(), Some(attachment));
        attachment.validate_for(&attachment.request.sandbox_id)
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("executing recovery must preserve the Home")
    }
}

struct Receiver {
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    claim: OperationContext,
    acknowledgements: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Receiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        let committed = self
            .store
            .read_admitted_sandbox_operation(
                &self.claim.sandbox_id,
                layer2_core::sandbox_shard_id(self.claim.sandbox_id.as_str()),
            )
            .await?
            .unwrap();
        assert_eq!(committed.lease.op_id, self.claim.lease.op_id);
        assert_eq!(
            committed.lease.originating_fence(),
            self.claim.lease.originating_fence()
        );
        assert_eq!(committed.lease.op_fence, self.claim.lease.op_fence + 1);
        assert_eq!(
            committed.lease.deadline_at_ms,
            self.claim.lease.deadline_at_ms
        );
        assert_eq!(committed.lease.owner_member, "fixture-successor");
        assert_eq!(owner.instance_id, committed.lease.owner_member);
        assert_eq!(owner.epoch, self.claim.owner_epoch + 1);
        assert_eq!(owner.epoch, committed.owner_epoch);
        let status = self.adapter.runtime_status(handle).await.unwrap();
        assert_eq!(owner.runtime.sandbox_id, status.sandbox_id);
        assert_eq!(owner.runtime.generation, status.generation);
        assert_eq!(owner.runtime.home_identity, status.home_identity);
        assert_eq!(owner.runtime.boot_id, status.boot_id);
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "fixture-challenge".into(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    async fn confirm(
        &self,
        _: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        assert_eq!(confirmation.nonce, "fixture-challenge");
        self.acknowledgements.fetch_add(1, Ordering::Relaxed);
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }
}

fn worker(
    fixture: &Fixture,
    harness: &Harness,
    adapter: Arc<AllocationCounter>,
    custody: Arc<MongoSandboxCredentialStore>,
    routing: DispatchRouting,
    member: &str,
    acknowledgements: Arc<AtomicUsize>,
) -> Arc<SandboxWorker> {
    let store = Arc::new(fixture.store.clone());
    let config = SandboxWorkerConfig::new(member, "fixture", IMAGE, harness.policy.clone())
        .with_home_policy(Some(HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        }));
    let worker = SandboxWorker::new(
        harness.worker_dependencies(store.clone(), adapter.clone(), harness.credentials.clone()),
        config,
    );
    let receiver = DurableSandboxReceiverCustody::new(
        Arc::new(MongoOperationGrant {
            store: store.clone(),
            routing,
        }),
        Arc::new(Receiver {
            store: store.clone(),
            adapter: adapter.clone(),
            claim: fixture.ctx.clone(),
            acknowledgements,
        }),
    );
    worker
        .install_scoped_operations(
            store.clone(),
            receiver,
            RetainedSandboxEffects {
                worker: Arc::downgrade(&worker),
                store: store.clone(),
                managed_credentials: None,
                credential_store: custody.clone(),
                image_update: NativeImageUpdate::new(
                    store,
                    adapter,
                    Arc::new(NoopFundingAdapter),
                    harness.credentials.clone(),
                    custody,
                    "fixture".into(),
                ),
            },
        )
        .unwrap();
    worker
}

pub(in crate::sandbox::worker_tests) async fn assert_cold_allocation_reconciled() {
    for applied in [false, true] {
        let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let mut sandbox = harness.create().await;
        let key = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
        sandbox.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key.sha256(),
        };
        let material =
            ManagedSandboxCredentials::provided_material(&sandbox.id, &sandbox.owner, &[], &key)
                .unwrap();
        let fixture = admit_cold_fixture(sandbox).await;
        let id = fixture.ctx.sandbox_id.clone();
        let custody = Arc::new(fixture.store.create_credential_custody_fixture().await);
        custody.insert(material).await.unwrap();
        let home = Arc::new(Home {
            scope: HomeVolumeScope::from_authority("fixture-cold-storage", &["fixture-controller"])
                .unwrap(),
            attachment: Mutex::default(),
        });
        let mut deployment = CodexSandboxSpec::default();
        deployment.deployment.image.uri = IMAGE.into();
        let hosted = Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), deployment)
                .with_home_volumes(home.clone()),
        );
        let fault = Arc::new(ColdAllocationFault::new(if applied {
            ColdAllocationInterruption::AfterProviderApply
        } else {
            ColdAllocationInterruption::BeforeProviderCall
        }));
        let adapter = Arc::new(AllocationCounter {
            fault: Some(fault.clone()),
            adapter: hosted.clone(),
            calls: AtomicUsize::new(0),
        });
        let acknowledgements = Arc::new(AtomicUsize::new(0));
        harness.backend.record_credential_requests();
        let member = &fixture.ctx.lease.owner_member;
        let (_, dispatch) = routing(&fixture, member);
        let original = worker(
            &fixture,
            &harness,
            adapter.clone(),
            custody.clone(),
            dispatch.clone(),
            member,
            acknowledgements.clone(),
        );
        assert_eq!(
            original
                .run_due_in(SystemTime::now(), &dispatch)
                .await
                .unwrap(),
            1
        );
        let before = sandbox_row(&fixture).await;
        let recorded = before
            .get_document("op_create_allocation_dispatch")
            .unwrap();
        let key = DeterministicKeyTree::runtime_allocation_name(id.as_str());
        assert_eq!(recorded.get_str("allocation_id").unwrap(), key);
        assert_eq!(before.get_str("status").unwrap(), "provisioning");
        assert!(fixture
            .store
            .get_sandbox(&id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .is_none());
        let attempts = fault.attempts();
        let [initial] = attempts.as_slice() else {
            panic!("expected exactly one interrupted allocation")
        };
        assert_eq!(initial.allocation_key, key);
        assert_eq!(initial.applied.is_some(), applied);
        assert_eq!(
            hosted.runtime_inventory().await.unwrap().len(),
            usize::from(applied)
        );
        assert_eq!(acknowledgements.load(Ordering::Relaxed), 0);
        assert!(harness.backend.bootstrap_requests().is_empty());
        assert!(harness.backend.bootstrap_sandbox_owners().is_empty());
        drop(original);

        let now = fixture
            .store
            .sandbox_phases("provisioning")
            .server_time_ms()
            .await
            .unwrap();
        assert_eq!(fixture.rows.update_one(
            doc! {"_id": id.as_str(), "op_lease.op_fence": i64::try_from(fixture.ctx.lease.op_fence).unwrap()},
            doc! {"$set": {"op_lease.lease_until_ms": now - 1}},
        ).await.unwrap().matched_count, 1);
        let shard = layer2_core::sandbox_shard_id(id.as_str());
        let restarted = reopen(&fixture).await;
        let restarted_custody = Arc::new(restarted.store.create_credential_custody_fixture().await);
        let previous = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(previous) = restarted
                    .store
                    .read_admitted_sandbox_operation(&id, shard)
                    .await
                    .unwrap()
                {
                    break previous;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            previous.lease.deadline_at_ms,
            fixture.ctx.lease.deadline_at_ms
        );
        assert!(previous.lease.deadline_at_ms > now);
        assert!(!restarted
            .store
            .confirm_recorded_cold_allocation(&previous)
            .await
            .unwrap());
        let (_, dispatch) = routing(&restarted, "fixture-successor");
        let successor = worker(
            &restarted,
            &harness,
            adapter,
            restarted_custody,
            dispatch.clone(),
            "fixture-successor",
            acknowledgements.clone(),
        );
        assert_eq!(
            successor
                .run_due_in(SystemTime::now(), &dispatch)
                .await
                .unwrap(),
            1
        );

        let after = restarted.store.get_sandbox(&id).await.unwrap().unwrap();
        assert_eq!(after.status, SandboxStatus::Active);
        let binding = after.runtime.unwrap();
        let inventory = hosted.runtime_inventory().await.unwrap();
        let [runtime] = inventory.as_slice() else {
            panic!("recovery must preserve one runtime")
        };
        assert_eq!(runtime.handle.0, binding.runtime_id);
        assert_eq!(home.inventory().await.unwrap().len(), 1);
        let attempts = fault.attempts();
        let [first, replay] = attempts.as_slice() else {
            panic!("expected one original allocation and one replay")
        };
        assert_eq!(first.sandbox_id, id.as_str());
        assert_eq!(replay.sandbox_id, first.sandbox_id);
        assert_eq!(replay.allocation_key, first.allocation_key);
        assert_eq!(replay.generation, first.generation);
        assert_eq!(replay.applied.as_ref(), Some(&runtime.handle));
        if applied {
            assert_eq!(first.applied, replay.applied);
        }
        let requests = harness.backend.bootstrap_requests();
        let [(handle, bootstrap)] = requests.as_slice() else {
            panic!("expected only the successor Bootstrap")
        };
        assert_eq!(handle, &runtime.handle);
        assert_eq!(bootstrap.authority_fence, fixture.ctx.lease.op_fence + 1);
        let provenance = bootstrap.provenance.as_ref().unwrap();
        assert_eq!(provenance.originating_fence, fixture.ctx.lease.op_fence);
        assert_eq!(Some(&provenance.runtime.boot_id), binding.boot_id.as_ref());
        assert_eq!(
            harness.backend.bootstrap_sandbox_owners(),
            [SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                instance_id: "fixture-successor".into(),
                epoch: fixture.ctx.owner_epoch + 1,
                runtime: provenance.runtime.clone(),
            }]
        );
        assert_eq!(acknowledgements.load(Ordering::Relaxed), 1);
        fixture.drop_database().await;
    }
}
