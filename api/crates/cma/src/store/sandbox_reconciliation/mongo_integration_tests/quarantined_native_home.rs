use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::{
    runtime_routing::MongoRuntimeRouting,
    sandbox_mongo::{commit_transaction, CommitOutcome},
    sandbox_mongo_integration_tests::native_home_fixture::native_home,
    sandbox_quarantine::FIELD,
    work_schema,
};
use layer2_core::sandbox::SandboxHomeRecovery;
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolControl, NativePoolSpec, NativePoolStatus,
};
use layer3_adapter::hosted::{HostedAgentOpenSettings, HostedBackend};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{
    AgentOpenReceipt, FencedReceipt, FencedRequest, RequestFrame, ResponseFrame,
};
use layer3_adapter::{
    AgentLaunch, ConversationChannel, ConversationUpdate, InventoryCursor, Result, RuntimeHandle,
    RuntimeObservation,
};

struct Provider {
    claims: Arc<Mutex<Vec<NativePoolClaim>>>,
    runtimes: Mutex<Vec<RuntimeObservation>>,
}

struct ClaimCursor(Arc<Mutex<Vec<NativePoolClaim>>>);
#[async_trait::async_trait]
impl InventoryCursor<NativePoolClaim> for ClaimCursor {
    async fn advance(&mut self) -> Result<Option<Vec<NativePoolClaim>>> {
        Ok(Some(self.0.lock().await.clone()))
    }
}

#[derive(Clone)]
struct RoutedHomes(Arc<Homes>);

#[async_trait::async_trait]
impl InventoryCursor<HomeVolumeAttachment> for RoutedHomes {
    async fn advance(&mut self) -> Result<Option<Vec<HomeVolumeAttachment>>> {
        self.0.inventory().await.map(Some)
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for RoutedHomes {
    fn inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>> {
        Some(Box::new(self.clone()))
    }
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        self.0.inventory().await
    }
    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        self.0.prepare(request).await
    }
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        self.0.verify(attachment).await
    }
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()> {
        self.0.remove(request, receipt).await
    }
}

#[async_trait::async_trait]
impl HostedBackend for Provider {
    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        Some(self)
    }
    fn native_pools_for_home(
        &self,
        home: &HomeVolumeRequest,
    ) -> Result<Option<&dyn NativePoolControl>> {
        Ok(home.policy.is_native_vct().then_some(self))
    }
    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        Ok(self.runtimes.lock().await.clone())
    }
    async fn reclaim(&self, observed: &RuntimeObservation) -> Result<()> {
        self.runtimes
            .lock()
            .await
            .retain(|runtime| runtime != observed);
        Ok(())
    }
    async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        panic!("startup does not provision runtimes")
    }
    async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
        panic!("the fixture has no live process")
    }
    async fn open_agent(
        &self,
        _: &RuntimeHandle,
        _: FencedRequest<AgentLaunch>,
        _: Option<String>,
        _: HostedAgentOpenSettings,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<(ConversationChannel, FencedReceipt<AgentOpenReceipt>)> {
        panic!("startup does not open Agents")
    }
    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("the fixture has no live process")
    }
}

#[async_trait::async_trait]
impl NativePoolControl for Provider {
    fn claim_inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<NativePoolClaim>>> {
        Some(Box::new(ClaimCursor(self.claims.clone())))
    }
    async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        Ok(self.claims.lock().await.clone())
    }
    async fn reclaim_claim(&self, claim: &NativePoolClaim) -> Result<()> {
        self.claims
            .lock()
            .await
            .retain(|retained| retained != claim);
        Ok(())
    }
    async fn cleanup_retained_home(&self, _: &HomeVolumeAttachment) -> Result<()> {
        panic!("the quarantined native home must stay in custody")
    }
    fn plan(&self, _: &NativePoolSpec) -> Result<NativePoolConfiguration> {
        panic!("startup does not plan pool capacity")
    }
    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> Result<NativePoolStatus> {
        panic!("startup does not configure pools in this fixture")
    }
    async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        Ok(Vec::new())
    }
    async fn resize(&self, _: &NativePoolBinding, _: u32) -> Result<NativePoolStatus> {
        panic!("startup does not resize pools in this fixture")
    }
    async fn claim(&self, _: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        panic!("startup does not allocate claims")
    }
    async fn observe_claim(&self, claim: &NativePoolClaim) -> Result<NativePoolClaim> {
        Ok(claim.clone())
    }
    async fn adopt_home(&self, _: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        panic!("startup does not adopt a quarantined home")
    }
    async fn plan_cleanup(&self, _: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        panic!("startup reaches cleanup through the original claim")
    }
    async fn cleanup(&self, _: &NativePoolCleanup) -> Result<()> {
        panic!("startup reaches cleanup through the original claim")
    }
}

#[tokio::test]
#[ignore = "requires the disposable MongoDB replica contract runner"]
async fn retained_sandbox_quarantine_preserves_native_claim_and_home_through_startup() {
    let (client, name, store) = database().await;
    store
        .exercise_quarantined_custody(&client.database(&name), None)
        .await;
}

impl MongoSandboxStore {
    pub(crate) async fn exercise_quarantined_custody(
        &self,
        db: &mongodb::Database,
        routing: Option<DispatchRouting>,
    ) {
        let mut session = db.client().start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        work_schema::floor::retain(self, &mut session)
            .await
            .unwrap();
        work_schema::floor::retain_managed_machine_origin(self, &mut session)
            .await
            .unwrap();
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        let mut sandbox = active_sandbox("sbx_quarantined_home");
        let retained = native_home(&sandbox.id);
        let mut attachment = retained.attachment().unwrap();
        let mut claim = retained
            .native_pool
            .as_ref()
            .and_then(|pool| pool.claim.clone())
            .unwrap();
        sandbox.lifecycle.home = Some(Box::new(retained));
        sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity: attachment.identity().unwrap(),
            source_generation: 1,
            resume_pause: None,
        }));
        let mut suspended_runtime = sandbox.runtime.take().unwrap();
        suspended_runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        suspended_runtime.runtime_version = claim.request.pool.spec.image.uri.clone();
        sandbox.lifecycle.suspended_runtime = Some(Box::new(suspended_runtime));
        sandbox.status = SandboxStatus::Paused;
        sandbox.work = SandboxWorkState::new(SandboxWorkStep::None, sandbox.updated_at.clone());
        let mut raw = sandbox_document(&sandbox, 0).unwrap();
        raw.insert("document_schema_version", work_schema::RENEWED_VERSION);
        let record = raw.get_document_mut("record").unwrap();
        record
            .get_document_mut("lifecycle")
            .unwrap()
            .insert("runtime_image_origin", "managed_machine");
        record
            .get_document_mut("work")
            .unwrap()
            .insert("authority_protocol", "renewed_v1");
        assert!(
            matches!(read_sandbox(&raw), Err(SandboxStoreError::Corrupt(reason))
            if reason == "runtime image origin disagrees with ordinary-work envelope")
        );
        let mut inserted = raw.clone();
        if routing.is_some() {
            inserted.insert(FIELD, doc! {"reason": "fixture-corrupt-aggregate"});
            // Each provider alias advertises a different Sandbox from the
            // quarantined aggregate. The physical identities are retained.
            claim.request.home.sandbox_id = "sbx_foreign_claim".into();
            claim.request.home.volume_id = "home_foreign_claim".into();
            attachment.request.sandbox_id = "sbx_foreign_home".into();
            let origin = attachment.receipt.native_authority.as_mut().unwrap();
            origin.claim.request.home = attachment.request.clone();
            attachment.receipt.request_sha256 = attachment.request.computed_sha256();
            attachment.validate_for("sbx_foreign_home").unwrap();
        }
        self.sandboxes.insert_one(inserted).await.unwrap();
        let homes = Arc::new(Homes::default());
        homes
            .stored
            .lock()
            .await
            .insert(attachment.request.volume_id.clone(), attachment.clone());
        let orphan = home(&homes, &SandboxId("sbx_unrelated_orphan".into())).await;
        let mut orphan_claim = native_home(&SandboxId("sbx_orphan_claim".into()))
            .native_pool
            .unwrap()
            .claim
            .unwrap();
        orphan_claim.uid = "unrelated-claim-uid".into();
        let retained_runtime = RuntimeObservation {
            sandbox_id: if routing.is_some() {
                "sbx_foreign_runtime".into()
            } else {
                sandbox.id.to_string()
            },
            generation: 1,
            handle: RuntimeHandle("agent-sandbox:member:sandbox-uid".into()),
            image_sha256: "a".repeat(43),
            spec_fingerprint: "b".repeat(43),
            runtime_contract: "4".into(),
            lifecycle: layer3_adapter::RuntimeLifecycle {
                state: "stopped".into(),
                reason: None,
            },
        };
        let orphan_runtime = RuntimeObservation {
            sandbox_id: "sbx_orphan_runtime".into(),
            handle: RuntimeHandle("agent-sandbox:orphan:orphan-uid".into()),
            ..retained_runtime.clone()
        };
        let provider = Arc::new(Provider {
            claims: Arc::new(Mutex::new(vec![claim.clone(), orphan_claim])),
            runtimes: Mutex::new(vec![retained_runtime.clone(), orphan_runtime]),
        });
        let adapter = CodexAdapter::new(provider.clone(), CodexSandboxSpec::default())
            .with_home_volumes(Arc::new(RoutedHomes(homes.clone())));
        let reconciler = SandboxReconciler::new(
            Arc::new(self.clone()),
            Arc::new(adapter),
            Arc::new(SandboxPolicy::default()),
            "fixture-quarantine".into(),
        );
        MongoRuntimeRouting::open(db, "fixture-quarantine", false)
            .await
            .unwrap();
        if let Some(routing) = routing {
            use layer2_core::sandbox::store::SandboxReconciliationStore;
            let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
            let scope = view.work_scope().unwrap();
            self.claim_global_reconciliation("fixture-quarantine", &scope)
                .await
                .unwrap()
                .unwrap();
            let rows = db.collection::<mongodb::bson::Document>("native_cold_pool_retirements");
            let key =
                doc! {"_id": {"deployment": "fixture-quarantine", "orphan_reconciliation": true}};
            let valid = rows.find_one(key.clone()).await.unwrap().unwrap();
            let mut damaged = valid.clone();
            damaged.insert("lease_until", mongodb::bson::Bson::Null);
            rows.replace_one(key.clone(), &damaged).await.unwrap();
            let reconciler =
                reconciler.with_dispatch_routing(routing, Arc::new(self.clone()), true);
            assert!(reconciler.run_due(SystemTime::now()).await.unwrap());
            assert!(homes.removed.lock().await.is_empty());
            assert_eq!(
                HostedBackend::inventory(provider.as_ref())
                    .await
                    .unwrap()
                    .len(),
                2
            );
            assert_eq!(provider.inventory_claims().await.unwrap().len(), 2);
            assert_eq!(rows.find_one(key.clone()).await.unwrap(), Some(damaged));
            rows.replace_one(key, valid).await.unwrap();
            for _ in 0..8 {
                if reconciler.run_due(SystemTime::now()).await.unwrap() {
                    break;
                }
            }
        } else {
            reconciler
                .initialize_before_workers(SystemTime::now())
                .await
                .unwrap();
        }
        let mut stored = self
            .sandboxes
            .find_one(doc! {"_id":sandbox.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(stored.remove(FIELD).is_some());
        assert_eq!(stored.to_vec().unwrap(), raw.to_vec().unwrap());
        assert_eq!(provider.inventory_claims().await.unwrap(), [claim]);
        assert_eq!(
            HostedBackend::inventory(provider.as_ref()).await.unwrap(),
            [retained_runtime]
        );
        assert_eq!(homes.inventory().await.unwrap(), [attachment]);
        assert_eq!(*homes.removed.lock().await, [orphan.attachment().unwrap()]);
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires the disposable MongoDB replica contract runner"]
async fn startup_event_gap_quarantines_only_the_damaged_binding() {
    use layer2_core::sandbox::store::{ReconciliationSandbox, SandboxEventStore};
    use layer2_core::sandbox::{SandboxEvent, SandboxEventKind};

    for missing_seq in [1, 2] {
        let (client, name, mut store) = database().await;
        let db = client.database(&name);
        let mut broken = active_sandbox("sbx_a_event_gap");
        let retained = native_home(&broken.id);
        let attachment = retained.attachment().unwrap();
        let claim = retained
            .native_pool
            .as_ref()
            .unwrap()
            .claim
            .clone()
            .unwrap();
        let runtime = broken.runtime.as_mut().unwrap();
        runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        runtime.runtime_version = claim.request.pool.spec.image.uri.clone();
        broken.lifecycle.home = Some(Box::new(retained));
        let raw = sandbox_document(&broken, 3).unwrap();
        assert_eq!(read_sandbox(&raw).unwrap(), broken);
        store.sandboxes.insert_one(raw.clone()).await.unwrap();
        for seq in [1, 2, 3].into_iter().filter(|seq| *seq != missing_seq) {
            let event = SandboxEvent {
                sandbox_id: broken.id.clone(),
                seq,
                appended_at: BEFORE.into(),
                kind: if seq == 1 {
                    SandboxEventKind::Created
                } else {
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Provisioning,
                        to: SandboxStatus::Installing,
                    }
                },
            };
            store
                .sandbox_events
                .insert_one(crate::store::sandbox_events::event_document(&event).unwrap())
                .await
                .unwrap();
        }
        let homes = Arc::new(Homes::default());
        homes
            .stored
            .lock()
            .await
            .insert(attachment.request.volume_id.clone(), attachment.clone());
        let retained_runtime = RuntimeObservation {
            sandbox_id: broken.id.to_string(),
            generation: 1,
            handle: RuntimeHandle(broken.runtime.as_ref().unwrap().runtime_id.clone()),
            image_sha256: "a".repeat(43),
            spec_fingerprint: "b".repeat(43),
            runtime_contract: "4".into(),
            lifecycle: layer3_adapter::RuntimeLifecycle {
                state: "stopped".into(),
                reason: None,
            },
        };
        let provider = Arc::new(Provider {
            claims: Arc::new(Mutex::new(vec![claim.clone()])),
            runtimes: Mutex::new(vec![retained_runtime.clone()]),
        });
        let adapter = Arc::new(
            CodexAdapter::new(provider.clone(), CodexSandboxSpec::default())
                .with_home_volumes(homes.clone()),
        );

        let startup = |store: &MongoSandboxStore| {
            SandboxReconciler::new(
                Arc::new(store.clone()),
                adapter.clone(),
                Arc::new(SandboxPolicy::default()),
                "fixture-quarantine".into(),
            )
        };
        let key = doc! {"_id": broken.id.as_str()};
        assert_eq!(
            startup(&store)
                .initialize_before_workers(SystemTime::now())
                .await,
            Err(SandboxStoreError::SequenceConflict),
            "startup containment defaults off"
        );
        assert_eq!(
            store.sandboxes.find_one(key.clone()).await.unwrap(),
            Some(raw.clone())
        );
        store.startup_document_containment = true;

        let cleanup = doc! {"fixture": true};
        store
            .sandboxes
            .update_one(
                key.clone(),
                doc! {"$set": {"channel_reuse_cleanup_execution": &cleanup}},
            )
            .await
            .unwrap();
        let reconciler = startup(&store);
        reconciler
            .initialize_before_workers(SystemTime::now())
            .await
            .unwrap();
        assert!(reconciler.binding_is_held(&broken.id));
        let mut protected = store
            .sandboxes
            .find_one(key.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            protected.remove("channel_reuse_cleanup_execution"),
            Some(cleanup.into())
        );
        assert_eq!(protected, raw, "the cleanup owner keeps its row intact");
        store
            .sandboxes
            .update_one(
                key.clone(),
                doc! {"$unset": {"channel_reuse_cleanup_execution": ""}},
            )
            .await
            .unwrap();

        let healthy = active_sandbox("sbx_z_healthy");
        store.create_sandbox(healthy.clone()).await.unwrap();

        startup(&store)
            .initialize_before_workers(SystemTime::now())
            .await
            .unwrap();
        let mut stored = store.sandboxes.find_one(key).await.unwrap().unwrap();
        let marker = stored.remove(FIELD).unwrap();
        assert_eq!(
            marker.as_document().unwrap().get_str("reason").unwrap(),
            "sandbox_event_sequence_gap"
        );
        assert_eq!(
            stored, raw,
            "the marker preserves the aggregate and its ownership"
        );
        assert!(matches!(
            store.reconciliation_sandbox(&broken.id).await.unwrap(),
            ReconciliationSandbox::Quarantined
        ));
        assert_eq!(provider.inventory_claims().await.unwrap(), [claim]);
        assert_eq!(
            HostedBackend::inventory(provider.as_ref()).await.unwrap(),
            [retained_runtime]
        );
        assert_eq!(homes.inventory().await.unwrap(), [attachment]);
        assert!(homes.removed.lock().await.is_empty());
        let recovered = store.get_sandbox(&healthy.id).await.unwrap().unwrap();
        assert_eq!(recovered.status, SandboxStatus::Failed);
        assert!(recovered.runtime.is_none());
        let events = store.sandbox_events(&healthy.id, 0, 10).await.unwrap();
        assert!(events.iter().any(|event| matches!(
            event.kind,
            SandboxEventKind::StatusChanged {
                to: SandboxStatus::Failed,
                ..
            }
        )));
        assert_eq!(
            store
                .sandboxes
                .count_documents(doc! {FIELD: {"$exists": true}})
                .await
                .unwrap(),
            1
        );
        db.drop().await.unwrap();
    }
}
