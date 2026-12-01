use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, WorkAuthorityProtocol,
    WORK_LEASE_SECONDS,
};
use mongodb::bson::{doc, Document};
use mongodb::options::ClientOptions;
use mongodb::Client;

async fn fail_command(admin: &Client, times: i32, data: Document) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": times}, "data": data,
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn installing_publication_recovers_under_both_worker_modes() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    for replicas in [false, true] {
        let database = format!("cma_installing_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(database.clone());
        let client = Client::with_options(options).unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, &database)
                .await
                .unwrap()
                .with_renewable_work(replicas),
        );
        let h = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let worker = |holder| {
            let mut config =
                SandboxWorkerConfig::new(holder, "test", runtime_image(), h.policy.clone())
                    .with_execution(Default::default())
                    .with_replicas(replicas);
            config.retry_delay = Duration::from_secs(1);
            SandboxWorker::new(
                SandboxWorkerDependencies {
                    store: store.clone(),
                    adapter: h.adapter.clone(),
                    credentials: h.credentials.clone(),
                    workspaces: Arc::new(WorkspaceRecorder {
                        actions: h.actions.clone(),
                    }),
                    registry: h.registry.clone(),
                    updates: DurableAgentUpdateRecorder::new(store.clone()),
                    operations: AgentOperationService::new(store.clone(), h.registry.clone()),
                },
                config,
            )
        };
        for case in ["abort", "revision", "allocation", "ack", "unknown", "death"] {
            let mut sandbox = h.create().await;
            sandbox.name = case.into();
            sandbox.work.execution = Some(Default::default());
            let id = sandbox.id.clone();
            let now = SystemTime::now();
            store
                .admit_sandbox(
                    SandboxAdmission::new(
                        sandbox,
                        SandboxAdmissionName::Allocate(case.into()),
                        10,
                        rfc3339_at(now),
                    )
                    .unwrap(),
                )
                .await
                .unwrap();
            let claim = store
                .claim_sandbox_work(
                    &id,
                    "initial",
                    rfc3339_at(now),
                    rfc3339_at(now + Duration::from_secs(1860)),
                )
                .await
                .unwrap()
                .unwrap();
            let lease = claim.work.lease.clone().unwrap();
            assert_eq!(
                claim.work.authority_protocol,
                Some(WorkAuthorityProtocol::RenewedV1)
            );
            assert!(lease.expires_at <= rfc3339_at(now + Duration::from_secs(WORK_LEASE_SECONDS)));
            assert!(!worker("successor").run_one(&id, now).await.unwrap());

            if matches!(case, "revision" | "allocation") {
                let mut changed = claim.clone();
                changed.revision += 1;
                if case == "revision" {
                    changed.name = "concurrent metadata".into();
                } else {
                    changed.lifecycle.runtime_generation_high_water = 2;
                }
                store.save_sandbox(claim.revision, changed).await.unwrap();
            }
            match case {
                "abort" => fail_command(&admin, 15, doc! {
                    "appName": &database, "failCommands": ["insert"],
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"],
                }).await,
                "ack" => fail_command(&admin, 6, doc! {
                    "appName": &database, "failCommands": ["commitTransaction"],
                    "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "injected commit reply loss"},
                }).await,
                "unknown" => fail_command(&admin, 6, doc! {
                    "appName": &database, "failCommands": ["commitTransaction"],
                    "errorCode": 2_i32, "errorLabels": ["UnknownTransactionCommitResult"],
                }).await,
                _ => {}
            }
            let first = if case == "death" {
                let spec = super::super::runtime_mapping::sandbox_spec(&claim, "test").unwrap();
                h.adapter
                    .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(1, spec))
                    .await
                    .unwrap();
                None
            } else {
                Some(
                    worker("initial")
                        .publish_provisioned_fixture(store.as_ref(), &claim, now)
                        .await,
                )
            };
            admin
                .database("admin")
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": "off",
                })
                .await
                .unwrap();
            let row = store.get_sandbox(&id).await.unwrap().unwrap();
            if case == "allocation" {
                assert_eq!(first.unwrap(), Err(SandboxStoreError::Conflict));
                assert_eq!(row.lifecycle.runtime_generation_high_water, 2);
                assert_eq!(row.work.lease.unwrap().fence, lease.fence);
                continue;
            }
            if case == "revision" {
                assert_eq!(row.name, "concurrent metadata");
                assert_eq!(row.work.next_fence, claim.work.next_fence);
            }
            if case == "abort" {
                assert_eq!(first, Some(Ok(true)));
                assert_eq!(row.work.attempts, 1);
                assert!(row.work.lease.is_none());
                assert_eq!(row.status, SandboxStatus::Provisioning);
            }
            if case == "unknown" {
                assert!(matches!(
                    first,
                    Some(Err(SandboxStoreError::Unavailable(_)))
                ));
                assert_eq!(row.work.lease.as_ref().unwrap().fence, lease.fence);
                assert_eq!(row.work.attempts, 0);
                assert_eq!(row.status, SandboxStatus::Provisioning);
            }
            let inventory = h.adapter.runtime_inventory().await.unwrap();
            let mut matching = inventory
                .iter()
                .filter(|entry| entry.sandbox_id == id.as_str());
            let runtime = matching.next().unwrap();
            assert!(matching.next().is_none());
            if matches!(case, "abort" | "death" | "unknown") {
                let due = row
                    .work
                    .lease
                    .as_ref()
                    .map_or(&row.work.ready_at, |lease| &lease.expires_at);
                let due = SystemTime::UNIX_EPOCH
                    + Duration::from_secs(seconds_from_rfc3339(due).unwrap());
                tokio::time::sleep(due.duration_since(SystemTime::now()).unwrap_or_default()).await;
                let now = SystemTime::now();
                let successor = store
                    .claim_sandbox_work(
                        &id,
                        "successor",
                        rfc3339_at(now),
                        rfc3339_at(now + Duration::from_secs(WORK_LEASE_SECONDS)),
                    )
                    .await
                    .unwrap()
                    .unwrap();
                assert!(worker("successor")
                    .publish_provisioned_fixture(store.as_ref(), &successor, now)
                    .await
                    .unwrap());
            } else {
                assert_eq!(first, Some(Ok(true)));
            }
            let row = store.get_sandbox(&id).await.unwrap().unwrap();
            assert_eq!(row.status, SandboxStatus::Installing);
            assert_eq!(row.work.step, SandboxWorkStep::RunInstall);
            assert!(row.work.lease.is_none());
            assert_eq!(row.runtime.unwrap().runtime_id, runtime.handle.0);
            assert_eq!(row.lifecycle.runtime_generation_high_water, 1);
            if matches!(case, "abort" | "death" | "unknown") {
                assert!(row.work.next_fence > claim.work.next_fence);
            }
            assert_eq!(h.adapter.runtime_inventory().await.unwrap(), inventory);
            let events = store.sandbox_events(&id, 0, 100).await.unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(
                        &event.kind,
                        SandboxEventKind::StatusChanged {
                            from: SandboxStatus::Provisioning,
                            to: SandboxStatus::Installing
                        }
                    ))
                    .count(),
                1,
                "{case}, replicas={replicas}"
            );
        }
        client.database(&database).drop().await.unwrap();
    }
}
