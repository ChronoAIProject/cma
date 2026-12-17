use super::*;
use crate::store::account_deletions::MongoAccountDeletionStore;
use crate::store::account_erasure::executor::tests::{at_step, Runtime};
use crate::store::sandbox_mongo_integration_tests::sandbox;
use crate::store::sandboxes::sandbox_document;
use mongodb::bson::{doc, Document};

struct UnusedKeys;

#[async_trait::async_trait]
impl ManagedKeyAuthority for UnusedKeys {
    async fn issued_keys(
        &self,
        _: &SubjectId,
        _: Option<&Sandbox>,
    ) -> Result<Vec<IssuedKey>, String> {
        panic!("Retire admission must fail before issuer I/O");
    }

    async fn key_active(
        &self,
        _: &SubjectId,
        _: Option<&Sandbox>,
        _: &str,
    ) -> Result<bool, String> {
        panic!("Retire admission must fail before issuer I/O");
    }

    async fn revoke(&self, _: &SubjectId, _: Option<&Sandbox>, _: &str) -> Result<(), String> {
        panic!("Retire admission must fail before issuer I/O");
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn retire_steps_surface_admission_failures() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = uuid::Uuid::new_v4().simple().to_string();
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let db = client.database(&format!("retire_admission_{app}"));
    let admin = client.database("admin");
    let deletion_store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let store = MongoSandboxStore::open(&client, db.name())
        .await
        .unwrap()
        .enable_agent_ownership("erasure-manager".into())
        .await
        .unwrap();
    let executor = ErasureExecutor::new(
        db.clone(),
        Arc::new(store),
        Arc::new(Runtime::default()),
        Arc::new(UnusedKeys),
        Options {
            billing_enabled: false,
            allocation_rollups_enabled: Some(false),
            agent_shared_observation: Some(false),
            retain_legal_consents: false,
            sandbox_claims: false,
            sandbox_claim_operations: None,
            transaction_drain_minimum_secs: 120,
            drain_qualification: None,
        },
        "fixture-deployment".into(),
    );
    let rows = db.collection::<Document>("sandboxes");
    for (step, name) in [
        (ErasureStep::RetireSandboxes, "retire_sandboxes"),
        (ErasureStep::ReleaseHomes, "release_homes"),
    ] {
        let deletion = at_step(&db, &deletion_store, name).await;
        let mut sandbox = sandbox("sbx_retire_admission_fixture");
        sandbox.owner = deletion.subject.clone().unwrap();
        rows.insert_one(sandbox_document(&sandbox, 0).unwrap())
            .await
            .unwrap();
        let filter = doc! {"_id": sandbox.id.as_str()};

        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
                "data": {"failCommands": ["update"], "appName": &app,
                    "namespace": format!("{}.sandbox_admissions", db.name()), "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let transient = Box::pin(executor.run(&deletion, step)).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert!(
            matches!(
                transient,
                Err(ErasureFailure::Transient {
                    reason: ErasureFailureCode::Unavailable,
                })
            ),
            "{transient:?}"
        );

        // Only Retire consumes this durable release origin. The Sandbox itself
        // still passes the owner census and the ReleaseHomes preflight.
        rows.update_one(
            filter.clone(),
            doc! {"$set": {
                "owner_slot_release_origin": "malformed",
            }},
        )
        .await
        .unwrap();
        let before = rows.find_one(filter.clone()).await.unwrap();
        let corrupt = Box::pin(executor.run(&deletion, step)).await;
        assert!(
            matches!(corrupt, Err(ErasureFailure::Blocked {
            reason: ErasureBlock::CorruptRecord { ref collection },
        }) if collection == "sandboxes"),
            "{corrupt:?}"
        );
        assert_eq!(rows.find_one(filter.clone()).await.unwrap(), before);
        let census = owner_sandboxes(&executor, &sandbox.owner).await.unwrap();
        let enumerated = census.iter().find(|entry| entry.id == sandbox.id).unwrap();
        assert_eq!(rows.delete_one(filter).await.unwrap().deleted_count, 1);
        assert!(
            !Box::pin(retired(&executor, enumerated)).await.unwrap(),
            "a Sandbox lost after enumeration retries without crediting finality"
        );
        let resumed = Box::pin(executor.run(&deletion, step)).await;
        assert!(
            matches!(&resumed, Ok(StepOutcome::Inventoried { counts, .. }) if counts.values().all(|count| *count == 0)),
            "the next fresh census can complete: {resumed:?}"
        );
    }
    db.drop().await.unwrap();
}
