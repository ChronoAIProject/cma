use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::admission_wake_test_support::CommitGate;
use cma_am_auth::AuthStore;
use futures_util::FutureExt;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxLifecycleCommand, SandboxLifecycleCommandResult};
use layer2_core::sandbox::SandboxReviveCause;
use std::time::{Duration, SystemTime};

const RETIRE_AT_MS: i64 = 1_800_000_000_000;

async fn retirement_owner(
    client: &Client,
    database: &str,
) -> (
    crate::store::MongoAuthStore,
    crate::auth::persistence::SubjectAuthState,
) {
    use crate::auth::{persistence::SubjectAuthState, profile::Profile};
    let key = crate::store::encryption::AuthEncryptionKey::from_base64(
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    let auth = crate::store::MongoAuthStore::open(client, database, "retirement-wake-test", &key)
        .await
        .unwrap();
    let owner = SubjectAuthState::new(
        SubjectId::new("owner"),
        Authorization::none(),
        Profile::default(),
        None,
    );
    assert!(auth.insert_subject(owner.clone()).await.unwrap());
    (auth, owner)
}

#[path = "sandbox_retirement_wake_recovery_tests.rs"]
mod recovery;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_seal_wakes_after_commit_and_replays_only_for_the_owner() {
    let gate = Arc::new(CommitGate::default());
    let client = gate.client().await;
    let (reader_client, name) = database("retirement_seal_wake").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut original = sandbox("sbx_retirement_seal_wake");
    original.credential.current = None;
    original.credential.delivered = false;
    original.name = "seal-wake".into();
    let mut same_owner = sandbox("sbx_retirement_later");
    same_owner.name = "later".into();
    let mut foreign = sandbox("sbx_retirement_foreign");
    foreign.name = "foreign".into();
    foreign.owner = SubjectId::new("foreign-owner");
    for row in [&original, &same_owner, &foreign] {
        store.create_sandbox(row.clone()).await.unwrap();
    }
    let events_before = store.sandbox_events(&original.id, 0, 20).await.unwrap();
    let wake = store.sandbox_admitted.clone();
    let reader = MongoSandboxStore::open(&reader_client, &name)
        .await
        .unwrap();
    let observer = {
        let gate = gate.clone();
        let wake = wake.clone();
        let id = original.id.clone();
        tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
                .await
                .unwrap();
            let early_wake = wake.notified().now_or_never().is_some();
            let before = reader.get_sandbox(&id).await;
            gate.release();
            (early_wake, before.unwrap())
        })
    };
    let request = RetireRequest {
        sandbox_id: &original.id,
        owner: &original.owner,
        op_id: "fixture-seal-wake",
        member: "fixture-sealer",
        now_ms: RETIRE_AT_MS,
    };
    gate.arm();
    let result = store
        .seal_retirement_with_wake(&request, |target, result| {
            assert_eq!(target, &original.id);
            assert!(matches!(result, RetirementOutcome::Sealed(_)));
            wake.notify_one();
        })
        .await
        .unwrap();
    let (early_wake, before) = observer.await.unwrap();
    let RetirementOutcome::Sealed(receipt) = result else {
        panic!("first retirement must seal");
    };
    assert!(!early_wake);
    assert_eq!(before, Some(original.clone()));
    assert!(wake.notified().now_or_never().is_some());
    assert!(wake.notified().now_or_never().is_none());

    let replacement = MongoSandboxStore::open(&reader_client, &name)
        .await
        .unwrap();
    let sealed = replacement
        .get_sandbox(&original.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    assert_eq!(sealed.revision, original.revision + 1);
    assert_eq!(sealed.lifecycle.home, original.lifecycle.home);
    let events = replacement
        .sandbox_events(&original.id, 0, 20)
        .await
        .unwrap();
    assert_eq!(events.len(), events_before.len() + 1);
    assert!(events.starts_with(&events_before));
    assert_eq!(
        events.last().unwrap().kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Retiring,
        }
    );

    let replay = RetireRequest {
        sandbox_id: &original.id,
        owner: &original.owner,
        op_id: &receipt.op_id,
        member: "fixture-successor",
        now_ms: RETIRE_AT_MS + 1,
    };
    let refused = RetireRequest {
        owner: &foreign.owner,
        ..replay
    };
    assert!(matches!(
        replacement
            .seal_retirement_with_wake(&refused, |_, _| panic!("refused delete woke"))
            .await,
        Err(SandboxStoreError::NotFound)
    ));
    for _ in 0..3 {
        assert_eq!(
            replacement
                .seal_retirement_with_wake(&replay, |id, _| {
                    assert_eq!(id, &original.id);
                    replacement.sandbox_admitted.notify_one();
                })
                .await
                .unwrap(),
            RetirementOutcome::Replayed(receipt.clone())
        );
    }
    let wake = replacement.sandbox_admitted.clone();
    assert!(wake.notified().now_or_never().is_some());
    assert!(wake.notified().now_or_never().is_none());
    assert_eq!(
        replacement.get_sandbox(&original.id).await.unwrap(),
        Some(sealed)
    );
    assert_eq!(
        replacement
            .sandbox_events(&original.id, 0, 20)
            .await
            .unwrap(),
        events
    );
    for untouched in [same_owner, foreign] {
        assert_eq!(
            replacement.get_sandbox(&untouched.id).await.unwrap(),
            Some(untouched)
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_seal_wakes_after_confirming_an_ambiguous_commit() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let (_, name) = database("retirement_seal_ack").await;
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_retirement_ack");
    parent.credential.current = None;
    parent.credential.delivered = false;
    store.create_sandbox(parent.clone()).await.unwrap();
    let before = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-lose-seal-reply",
        member: "fixture-sealer",
        now_ms: RETIRE_AT_MS,
    };
    let admin = admin.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 5_i32},
            "data": {
                "appName": &name, "failCommands": ["commitTransaction"],
                "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "fixture hid the commit reply"},
            },
        })
        .await
        .unwrap();
    let seal = store
        .seal_retirement_with_wake(&request, |id, _| {
            assert_eq!(id, &parent.id);
            store.sandbox_admitted.notify_one();
        })
        .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let RetirementOutcome::Sealed(receipt) = seal.unwrap() else {
        panic!("the committed seal must be confirmed");
    };
    let wake = store.sandbox_admitted.clone();
    assert!(wake.notified().now_or_never().is_some());
    assert!(wake.notified().now_or_never().is_none());
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let row = peer
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("retirement_seal")
            .unwrap()
            .get_document("receipt")
            .unwrap(),
        &mongodb::bson::serialize_to_document(&receipt).unwrap()
    );
    let replay = peer
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap();
    assert_eq!(replay, RetirementOutcome::Replayed(receipt));
    let after = peer.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert_eq!(after.len(), before.len() + 1);
    assert!(after.starts_with(&before));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lifecycle_admission_wake_follows_committed_pause_and_resume_only() {
    for kind in [MajorOpKind::PauseSandbox, MajorOpKind::ReviveSandbox] {
        let gate = Arc::new(CommitGate::default());
        let client = gate.client().await;
        let database = format!("cma_lifecycle_wake_{}", uuid::Uuid::new_v4().simple());
        let store = MongoSandboxStore::open(&client, &database).await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let wake = store.sandbox_admitted.clone();
        let original = if kind == MajorOpKind::ReviveSandbox {
            store.seed_retained_paused_sandbox("sbx_wake_revive").await
        } else {
            super::active_pause_fixture(&store, "wake").await.0
        };
        let command = if kind == MajorOpKind::ReviveSandbox {
            SandboxLifecycleCommand::revive(
                original.id.clone(),
                original.owner.clone(),
                MINUTE.into(),
                SandboxReviveCause::ExplicitRequest,
            )
        } else {
            SandboxLifecycleCommand::pause(
                original.id.clone(),
                original.owner.clone(),
                MINUTE.into(),
                None,
            )
        };
        let foreign = SandboxLifecycleCommand::pause(
            original.id.clone(),
            SubjectId::new("wrong-owner"),
            MINUTE.into(),
            None,
        );
        assert!(wake.notified().now_or_never().is_none());
        assert!(matches!(
            store
                .commit_retained_lifecycle_command(&original, &foreign)
                .await,
            Err(SandboxStoreError::NotFound)
        ));
        assert!(wake.notified().now_or_never().is_none());
        let writer = store.clone();
        let input = original.clone();
        gate.arm();
        let task = tokio::spawn(async move {
            assert!(matches!(
                writer
                    .commit_retained_lifecycle_command(&input, &command)
                    .await
                    .unwrap(),
                SandboxLifecycleCommandResult::Accepted(_)
            ));
        });
        tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
            .await
            .unwrap();
        let premature = wake.notified().now_or_never().is_some();
        let before = store.get_sandbox(&original.id).await.unwrap().unwrap();
        gate.release();
        task.await.unwrap();
        assert!(!premature, "{kind:?} cannot wake before durable commit");
        assert_eq!(before, original);
        assert!(wake.notified().now_or_never().is_some(), "{kind:?}");
        assert!(wake.notified().now_or_never().is_none());
        let next = store.get_sandbox(&original.id).await.unwrap().unwrap();
        assert_ne!(next.status, original.status);
        let lease = next.in_flight_operation().unwrap();
        assert_eq!(lease.op_kind, kind);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        original.validate_operation_successor(lease, kind).unwrap();
        assert_eq!(
            lease.op_fence,
            original
                .operation_lease()
                .map_or(1, |prior| prior.op_fence + 1)
        );
        assert!(matches!(
            store
                .commit_retained_lifecycle_command(&next, &foreign)
                .await,
            Err(SandboxStoreError::NotFound)
        ));
        assert!(wake.notified().now_or_never().is_none());
        client.database(&database).drop().await.unwrap();
        client.shutdown().await;
    }
}
