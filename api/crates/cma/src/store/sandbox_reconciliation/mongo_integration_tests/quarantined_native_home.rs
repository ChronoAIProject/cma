use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::{
    runtime_routing::MongoRuntimeRouting,
    sandbox_mongo::{commit_transaction, CommitOutcome},
    sandbox_mongo_integration_tests::native_home_fixture::native_home,
    sandbox_quarantine::FIELD,
    work_schema,
};
use layer2_core::sandbox::{SandboxHomeRecovery, SandboxWorkState};
use layer3_adapter::agent_sandbox::NativePoolControl;
use layer3_adapter::hosted::HostedBackend;
use layer3_adapter::{RuntimeHandle, RuntimeObservation};

#[path = "quarantined_native_home/fixture.rs"]
mod fixture;
use fixture::{Provider, RoutedHomes};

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
        sandbox.work = SandboxWorkState::settled(sandbox.updated_at.clone());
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
            reconciler.initialize(SystemTime::now()).await.unwrap();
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
