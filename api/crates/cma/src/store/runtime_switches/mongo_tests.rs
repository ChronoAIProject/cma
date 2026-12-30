use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use cma_runtime_policy::{
    RegistryV1, Revision, RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell, SwitchValues,
};
use layer2_core::{
    runtime_switches::{
        ChangeCommand, ChangeId, ReasonCode, RuntimeSwitchService, RuntimeSwitchStore,
    },
    Authorization, Caller, Capability, SubjectId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ClientOptions,
    Client, Database,
};
use uuid::Uuid;

use super::*;

mod cancel_confirmation;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set with enableTestCommands"]
async fn runtime_settings_transactions_reconcile_uncertain_commit_and_replay_activity() {
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    let name = format!("runtime_switches_{}", Uuid::new_v4().simple());
    options.app_name = Some(name.clone());
    let client = Client::with_options(options).unwrap();
    let database = client.database(&name);
    let admin = client.database("admin");
    assert!(matches!(
        MongoRuntimeSwitchStore::connect(database.clone()).await,
        Err(SwitchFailure::Malformed)
    ));
    assert_eq!(schema::pending(&database).await.unwrap(), 4);
    while schema::apply_next(&database).await.unwrap() {}
    assert_eq!(schema::pending(&database).await.unwrap(), 0);
    let store = Arc::new(
        MongoRuntimeSwitchStore::connect(database.clone())
            .await
            .unwrap(),
    );
    assert_eq!(store.read().await, Err(SwitchFailure::Uninitialized));

    let epoch = Uuid::new_v4();
    let seed_id = ChangeId {
        epoch,
        operation_id: Uuid::new_v4(),
    };
    let subject = SubjectId::new("operator-fixture");
    let operator = Caller::new(
        subject.clone(),
        Authorization::new([Capability::ConfigurePlatform, Capability::ReadActivityLog]),
    );
    let mut values = RegistryV1::defaults(Scope::AgentManager);
    values.insert(RuntimeSwitchKey::SandboxDetailTimings, false);
    assert!(SeedPlan::dry_run(&[values.clone(), SwitchValues::default()]).is_err());
    let seeded = SeedPlan::dry_run(&[values.clone(), values.clone()]).unwrap();
    assert_eq!(seeded.values(), &values);
    let seed = seeded
        .initialize(&store, seed_id, subject.clone())
        .await
        .unwrap();
    assert_eq!(store.read().await.unwrap().overrides, values);
    assert_eq!(
        SeedPlan::dry_run(&[values.clone()])
            .unwrap()
            .initialize(&store, seed_id, subject.clone())
            .await
            .unwrap(),
        seed,
    );
    assert_eq!(
        SeedPlan::dry_run(&[values])
            .unwrap()
            .initialize(
                &store,
                ChangeId {
                    epoch,
                    operation_id: Uuid::new_v4()
                },
                subject
            )
            .await,
        Err(SwitchFailure::VersionConflict),
    );

    let cell = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let service = RuntimeSwitchService::new(store.clone(), cell.clone()).with_writes_enabled(true);
    let mut first = command(epoch, seed.version.revision);
    let second = command(epoch, seed.version.revision);
    let (a, b) = tokio::join!(
        service.change(&operator, first.clone()),
        service.change(&operator, second.clone())
    );
    let current = match (a, b) {
        (Ok(value), Err(SwitchFailure::VersionConflict)) => value,
        (Err(SwitchFailure::VersionConflict), Ok(value)) => {
            first = second;
            value
        }
        values => panic!("expected one winner and one revision conflict: {values:?}"),
    };
    assert_eq!(
        service.change(&operator, first.clone()).await.unwrap(),
        current
    );
    first.reason_code = ReasonCode::Rollback;
    assert_eq!(
        service.change(&operator, first).await,
        Err(SwitchFailure::OperationConflict)
    );

    let interrupted = command(epoch, current.version.revision);
    set_failpoint(&admin, &name, "insert", doc! {"errorCode": 121}, 1).await;
    assert_eq!(
        service.change(&operator, interrupted.clone()).await,
        Err(SwitchFailure::Unavailable)
    );
    assert_eq!(store.read().await.unwrap().version, current.version);
    assert!(store.receipt(interrupted.id()).await.unwrap().is_none());

    // Mongo executes the commit and injects the error in its reply. Force
    // every commit retry through this path so only the receipt proves success.
    set_failpoint(&admin, &name, "commitTransaction", doc! {
        "writeConcernError":{"code":50,"codeName":"MaxTimeMSExpired","errmsg":"fixture uncertain majority acknowledgment"},
        "errorLabels":["UnknownTransactionCommitResult"],
    }, 20).await;
    let acknowledged = service
        .change(&operator, interrupted.clone())
        .await
        .unwrap();
    off(&admin).await;
    assert_eq!(
        store.receipt(interrupted.id()).await.unwrap(),
        Some(acknowledged.clone())
    );
    assert_eq!(
        cell.for_operation(Instant::now()).version(),
        Some(&acknowledged.version)
    );

    let unconfirmed = command(epoch, acknowledged.version.revision);
    set_failpoint(
        &admin,
        &name,
        "commitTransaction",
        doc! {
            "errorCode": 1, "errorLabels":["UnknownTransactionCommitResult"],
        },
        20,
    )
    .await;
    assert_eq!(
        service.change(&operator, unconfirmed.clone()).await,
        Err(SwitchFailure::Unknown(unconfirmed.id()))
    );
    off(&admin).await;
    assert_eq!(store.read().await.unwrap().version, acknowledged.version);
    assert!(store.receipt(unconfirmed.id()).await.unwrap().is_none());
    let latest = service.change(&operator, unconfirmed).await.unwrap();

    let projection = RuntimeSwitchActivityProjection::new(&store);
    set_failpoint(&admin, &name, "insert", doc! {"errorCode": 121}, 1).await;
    assert_eq!(
        projection.project_page(&store, epoch).await,
        Err(SwitchFailure::Unavailable)
    );
    assert_eq!(
        store.receipt(latest.id).await.unwrap(),
        Some(latest.clone())
    );
    // MongoDB Server Error Codes lists DuplicateKey as 11000.
    const DUPLICATE_KEY_CODE: i32 = 11_000;
    set_failpoint(
        &admin,
        &name,
        "insert",
        doc! {"errorCode": DUPLICATE_KEY_CODE},
        1,
    )
    .await;
    assert_eq!(
        projection.project_page(&store, epoch).await,
        Err(SwitchFailure::Unavailable)
    );
    assert!(database
        .collection::<Document>(schema::CHECKPOINTS)
        .find_one(doc! {"_id":epoch.to_string()})
        .await
        .unwrap()
        .is_none());
    let stored_changes = store.history(epoch, Revision::ZERO, 10).await.unwrap();
    assert_eq!(stored_changes.len(), 4);
    assert_eq!(projection.project_page(&store, epoch).await.unwrap(), 4);
    database
        .collection::<Document>(schema::CHECKPOINTS)
        .delete_one(doc! {"_id":epoch.to_string()})
        .await
        .unwrap();
    assert_eq!(projection.project_page(&store, epoch).await.unwrap(), 4);
    assert_eq!(projection.project_page(&store, epoch).await.unwrap(), 0);
    assert_eq!(
        database
            .collection::<Document>("activity")
            .count_documents(doc! {})
            .await
            .unwrap(),
        4
    );
    database.drop().await.unwrap();
}

fn command(epoch: Uuid, revision: Revision) -> ChangeCommand {
    ChangeCommand {
        expected_epoch: epoch,
        expected_revision: revision,
        operation_id: Uuid::new_v4(),
        set: [(RuntimeSwitchKey::SilentSignIn, true)]
            .into_iter()
            .collect(),
        reset_keys: Vec::new(),
        reason_code: ReasonCode::Configure,
        issue_number: None,
    }
}

async fn set_failpoint(admin: &Database, app: &str, command: &str, mut data: Document, times: i32) {
    data.insert("appName", app);
    data.insert("failCommands", [Bson::String(command.into())].to_vec());
    admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":{"times":times},"data":data})
        .await
        .unwrap();
}

async fn off(admin: &Database) {
    admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
}
