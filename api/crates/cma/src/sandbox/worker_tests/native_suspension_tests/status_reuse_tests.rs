use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::{
    retained_worker, RetainedRuntimeObservation,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{doc, Document};

impl SandboxWorker {
    pub(in crate::sandbox::worker_tests) async fn verify_retained_resume_reuses_observed_boot() {
        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = format!("b3_revive_status_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await);
        let at = layer2_core::now_rfc3339();
        let (original, credential) = store
            .admit_provided_credential_pause_fixture(&custody, &at)
            .await;
        let shard = layer2_core::sandbox_shard_id(original.id.as_str());
        let pause = store
            .read_admitted_sandbox_operation(&original.id, shard)
            .await
            .unwrap()
            .unwrap();
        let adapter = Arc::new(RetainedRuntimeObservation::default());
        adapter.confirm_compute_absence();
        let worker = retained_worker(store.clone(), adapter).await;
        let receipt = worker.execute_retained_pause(&store, &pause).await.unwrap();
        assert_eq!(
            worker
                .publish_admitted_pause(&store, &pause, receipt, &at)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        let paused = store.get_sandbox(&original.id).await.unwrap().unwrap();
        let reviving = store
            .admit_provided_credential_revive_fixture(&paused, &at)
            .await;
        let ctx = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(ctx.lease.phase, OpExecPhase::Executing);
        assert!(reviving.runtime.is_none());
        assert!(
            ctx.runtime_generation
                > original
                    .runtime
                    .as_ref()
                    .unwrap()
                    .provision_generation
                    .unwrap()
        );
        let home = &reviving.retained_home_recovery().unwrap().home_identity;
        let boot = "b".repeat(32);
        let observed = serde_json::from_value(serde_json::json!({
            "sandbox_id": reviving.id.as_str(),
            "generation": ctx.runtime_generation,
            "home_identity": home,
            "boot_id": &boot,
            "installation_ready": true,
            "credential_ready": false,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        let adapter = Arc::new(RetainedRuntimeObservation::observing_reopen(
            observed,
            original.runtime.as_ref().unwrap().runtime_version.clone(),
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        assert_eq!(
            *adapter.received_credential_generation.lock().unwrap(),
            None
        );
        let receipt = worker
            .execute_retained_revive(&store, &ctx, None, &custody)
            .await
            .unwrap();

        let rows = client
            .database(&database)
            .collection::<Document>("sandboxes");
        let row = rows
            .find_one(doc! {"_id": reviving.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "reviving");
        assert_eq!(
            row.get_i64("runtime_generation").unwrap(),
            i64::try_from(ctx.runtime_generation).unwrap()
        );
        let dispatch = row.get_document("op_revive_dispatch").unwrap();
        assert_eq!(dispatch.get_str("boot_id").unwrap(), boot);
        assert_eq!(dispatch.get_str("home_identity").unwrap(), home);
        assert_eq!(adapter.runtime_status_reads.load(Ordering::Relaxed), 1);
        assert_eq!(adapter.reopen_calls(), 1);
        assert_ne!(
            original.runtime.as_ref().unwrap().boot_id.as_deref(),
            Some(boot.as_str())
        );
        assert_eq!(
            *adapter.received_credential_generation.lock().unwrap(),
            Some(credential.authority.generation)
        );

        let now = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        assert_eq!(
            receipt.publish(&store, &ctx, now, &at).await.unwrap(),
            Confirmed::Applied(())
        );
        let active = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        let binding = active.runtime.as_ref().unwrap();
        assert_eq!(binding.boot_id.as_deref(), Some(boot.as_str()));
        assert_eq!(binding.provision_generation, Some(ctx.runtime_generation));
        assert_eq!(active.lifecycle.home, paused.lifecycle.home);
        assert!(active.credential.delivered);
        assert_eq!(adapter.runtime_status_reads.load(Ordering::Relaxed), 1);
        client.database(&database).drop().await.unwrap();
    }
}
