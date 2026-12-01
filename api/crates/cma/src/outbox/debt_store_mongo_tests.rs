//! Replica-set contracts for the outbox repository.

use std::time::Duration;

use crate::store::outbox_debts::*;
use cma_am_mongo_primitives::{
    guarded::{preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome},
    transactions::{commit_with, CommitFailure, CommitOperation, CommitResolution},
};
use cma_service_migrations::{lifecycle_v2 as migration, operator_role, Release};
use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, OutboxStatus, SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    options::{ClientOptions, Credential, ReadConcern, WriteConcern},
    Client, ClientSession, Collection, Database,
};

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;
const CHANNEL: CompensationDebtKind = CompensationDebtKind::ChannelUnbind;
const HOME: CompensationDebtKind = CompensationDebtKind::HomeStorageRelease;
const URI: &str = "CHRONO_TEST_MONGODB_URI";
const FAILPOINT_URI: &str = "CHRONO_TEST_MONGODB_FAILPOINT_URI";
const FIXTURE_PASSWORD: &str = "fixture-only";
const FIXTURE_OWNER: &str = "fixture-owner";

struct Fixture {
    db: Database,
    store: OutboxDebtStore,
}

impl Fixture {
    async fn open() -> Self {
        let client =
            Client::with_uri_str(std::env::var(URI).expect("disposable replica set required"))
                .await
                .unwrap();
        let db = client.database(&format!("outbox_{}", uuid::Uuid::new_v4().simple()));
        Self {
            store: OutboxDebtStore::new(&db),
            db,
        }
    }

    fn rows(&self) -> Collection<Document> {
        cma_am_mongo_primitives::majority_collection(&self.db, migration::OUTBOX_DEBTS)
    }

    fn sandboxes(&self) -> Collection<Document> {
        self.db.collection("sandboxes")
    }

    async fn tx(&self) -> ClientSession {
        tx(self.db.client()).await
    }

    async fn migrate(&self) {
        self.db
            .run_command(operator_role(self.db.name(), migration::LEDGER))
            .await
            .unwrap();
        self.db
            .run_command(doc! {
                "createUser": "fixture-operator", "pwd": FIXTURE_PASSWORD,
                "roles": [
                    {"role": format!("{}_operator", migration::LEDGER), "db": self.db.name()},
                    {"role": "dbOwner", "db": self.db.name()},
                ],
            })
            .await
            .unwrap();
        let mut options = ClientOptions::parse(std::env::var(URI).unwrap())
            .await
            .unwrap();
        options.credential = Some(
            Credential::builder()
                .username("fixture-operator".to_owned())
                .password(FIXTURE_PASSWORD.to_owned())
                .source(self.db.name().to_owned())
                .build(),
        );
        let client = Client::with_options(options).unwrap();
        let database = client.database(self.db.name());
        let manifest = migration::manifest(&database).await.unwrap();
        let runner = migration::runner(&database).await.unwrap();
        runner.activate("disposable fixture").await.unwrap();
        let release = Release {
            source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        };
        assert_eq!(
            migration::apply(&runner, &manifest.checksum(), release)
                .await
                .unwrap()["outcome"],
            "completed"
        );
    }

    async fn put_parent(&self, origin: &Origin, status: &str, kind: &str) {
        self.sandboxes().insert_one(doc! {
            "_id": origin.sandbox_id.as_str(), "status": status, "owner": origin.owner_id.as_str(),
            "op_lease": lease(origin, kind), "revision": 1_i64, "owner_slot_released": status == "retiring",
        }).await.unwrap();
    }

    async fn transition(
        &self,
        session: &mut ClientSession,
        origin: &Origin,
        from: &str,
        set: Document,
    ) {
        assert_eq!(
            transition_with_fence(
                &self.sandboxes(),
                session,
                origin.sandbox_id.as_str(),
                origin.op_fence,
                from,
                doc! {"$set": set},
            )
            .await
            .unwrap(),
            TransitionOutcome::Applied
        );
    }

    async fn guard(&self, origin: &Origin, reserve: bool) -> GuardRef {
        self.put_parent(origin, "provisioning", "provision_sandbox")
            .await;
        let mut session = self.tx().await;
        let guard = self
            .store
            .put_guard(
                &mut session,
                origin,
                &origin.key_tree().credential_issuance_key(),
                1,
            )
            .await
            .unwrap();
        session.commit_transaction().await.unwrap();
        if reserve {
            let mut session = self.tx().await;
            assert_eq!(
                self.store
                    .record_mint_dispatch_intent(&mut session, &guard, &prepared())
                    .await
                    .unwrap(),
                DispatchReservation::Reserved
            );
            session.commit_transaction().await.unwrap();
            let mut session = self.tx().await;
            assert_eq!(
                self.store
                    .record_mint_dispatch_intent(&mut session, &guard, &prepared())
                    .await
                    .unwrap(),
                DispatchReservation::Existing
            );
            session.commit_transaction().await.unwrap();
        }
        guard
    }

    async fn row(&self, key: &str) -> Document {
        self.rows()
            .find_one(doc! {"_id": key})
            .await
            .unwrap()
            .unwrap()
    }

    async fn server_ms(&self) -> i64 {
        self.db
            .run_command(doc! {"hello": 1})
            .await
            .unwrap()
            .get_datetime("localTime")
            .unwrap()
            .timestamp_millis()
    }

    async fn wait_for_server_ms(&self, target: i64) -> i64 {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let now = self.server_ms().await;
                if now >= target {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("MongoDB clock advanced to the claim deadline")
    }

    async fn cleanup(self) {
        self.db.drop().await.unwrap();
    }
}

async fn tx(client: &Client) -> ClientSession {
    let mut session = client.start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    session
}

fn origin(id: &str, fence: u64) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(SandboxId(id.into())),
        sandbox_id: SandboxId(id.into()),
        owner_id: SubjectId::new(FIXTURE_OWNER),
        op_id: format!("fixture-op-{fence}"),
        op_fence: fence,
        write_fence: fence,
    }
}

fn lease(origin: &Origin, kind: &str) -> Document {
    let mut lease = doc! {"op_id": &origin.op_id, "op_fence": origin.write_fence as i64, "op_kind": kind, "phase": "executing"};
    if origin.write_fence != origin.op_fence {
        lease.insert("admitted_fence", origin.op_fence as i64);
    }
    lease
}

fn prepared() -> PreparedMintIdentity {
    PreparedMintIdentity {
        provider_identity: "fixture-provider".into(),
        request_digest: "a".repeat(64),
    }
}

fn channel(version: u64) -> PendingIntent {
    PendingIntent::ChannelUnbind(vec![UnbindTarget {
        channel_id: "fixture-channel".into(),
        connection_ref: "fixture-connection".into(),
        binding_id: "fixture-binding".into(),
        version,
    }])
}

fn known_key() -> CredentialTarget {
    CredentialTarget::Key {
        provider_identity: "fixture-provider".into(),
        provider_key_id: "fixture-key".into(),
    }
}

async fn payable(fixture: &Fixture, origin: &Origin, intent: PendingIntent) {
    let mut session = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .upsert_pending(&mut session, origin, &[intent], 2)
            .await
            .unwrap(),
        [InsertOutcome::Inserted]
    );
    session.commit_transaction().await.unwrap();
}

fn debt(origin: &Origin, kind: CompensationDebtKind) -> DebtRef {
    DebtRef {
        key: origin.debt_key(kind),
        kind,
        origin_fence: origin.op_fence,
    }
}

fn no_effect() -> ExpectedDebtGroup {
    ExpectedDebtGroup::NoEffect {
        evidence_id: "fixture-no-owned-effect".into(),
    }
}

#[test]
fn outbox_writer_pins_ws0_wire_key_and_shard_vectors() {
    let first = origin("sandbox-a", 7);
    for (kind, value, key) in [
        (
            CREDENTIAL,
            "credential_revoke",
            "8e9fbd979a2f10250241ac1a4abe7eea1bd1b802537de361d7a4a3c4d157fac0",
        ),
        (
            CHANNEL,
            "channel_unbind",
            "cbb4e814cfdead5b4c4d0339f7fe8fab9e6651e0d346a3c2c9d3dd8320e54550",
        ),
        (
            HOME,
            "home_storage_release",
            "349bcb0677c87a5d366cb5f4911e73bbae46c5ba0afd39ca2ccccc84b40579ff",
        ),
    ] {
        assert_eq!(kind.as_str(), value);
        assert_eq!(first.debt_key(kind), key);
        assert_eq!(migration::debt_key("sandbox-a", value, 7), key);
        let mut changed = first.clone();
        changed.op_id = "fixture-different-operation".into();
        assert_eq!(changed.debt_key(kind), key);
    }
    for (state, value) in [
        (OutboxStatus::GuardPending, "guard_pending"),
        (OutboxStatus::Pending, "pending"),
        (OutboxStatus::Settled, "settled"),
        (OutboxStatus::DeadLetter, "dead_letter"),
    ] {
        assert_eq!(state.as_str(), value);
        assert_eq!(
            serde_json::from_value::<OutboxStatus>(serde_json::json!(value)).unwrap(),
            state
        );
    }
    for (id, bucket) in [
        ("", 0),
        ("123456789", 294),
        ("sandbox-a", 222),
        ("sandbox-b", 356),
        ("☃", 852),
    ] {
        assert_eq!(sandbox_shard_id(id), bucket);
        assert_eq!(migration::sandbox_shard_id(id), bucket);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn outbox_writer_replay_leaves_transaction_usable() {
    abort_and_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_abort_leaves_no_debt_and_replay_checks_payload() {
    abort_and_replay().await;
}

async fn abort_and_replay() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    let key = origin.debt_key(CHANNEL);
    let mut session = fixture.tx().await;
    fixture
        .store
        .upsert_pending(&mut session, &origin, &[channel(1)], 2)
        .await
        .unwrap();
    session.abort_transaction().await.unwrap();
    assert_eq!(fixture.rows().count_documents(doc! {}).await.unwrap(), 0);

    payable(&fixture, &origin, channel(1)).await;
    let before = fixture.row(&key).await;
    let mut session = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .upsert_pending(&mut session, &origin, &[channel(1)], 9)
            .await
            .unwrap(),
        [InsertOutcome::Existing(OutboxStatus::Pending)]
    );
    fixture
        .transition(
            &mut session,
            &origin,
            "retiring",
            doc! {"fixture_companion": true},
        )
        .await;
    session.commit_transaction().await.unwrap();
    assert!(fixture
        .sandboxes()
        .find_one(doc! {"_id": "sandbox-a"})
        .await
        .unwrap()
        .unwrap()
        .get_bool("fixture_companion")
        .unwrap());
    let mut session = fixture.tx().await;
    assert!(matches!(
        fixture
            .store
            .upsert_pending(&mut session, &origin, &[channel(2)], 9)
            .await,
        Err(WriterError::DuplicateConflict)
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(fixture.row(&key).await, before);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn outbox_writer_duplicate_race_replays_outer_transaction() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    let key = origin.debt_key(CHANNEL);
    fixture
        .db
        .create_collection(migration::OUTBOX_DEBTS)
        .await
        .unwrap();
    let mut loser = fixture.tx().await;
    assert!(fixture
        .sandboxes()
        .find_one(doc! {"_id": origin.sandbox_id.as_str()})
        .session(&mut loser)
        .await
        .unwrap()
        .is_some());
    assert!(fixture
        .rows()
        .find_one(doc! {"_id": &key})
        .session(&mut loser)
        .await
        .unwrap()
        .is_none());
    payable(&fixture, &origin, channel(1)).await;
    let collision = fixture
        .store
        .upsert_pending(&mut loser, &origin, &[channel(1)], 3)
        .await;
    assert!(
        matches!(&collision, Err(WriterError::Mongo(error))
            if cma_am_mongo_primitives::transactions::is_confirmed_body_retry(error)),
        "snapshot collision must retain the driver's retry disposition: {collision:?}"
    );
    let _ = loser.abort_transaction().await;
    let mut replay = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .upsert_pending(&mut replay, &origin, &[channel(1)], 9)
            .await
            .unwrap(),
        [InsertOutcome::Existing(OutboxStatus::Pending)]
    );
    replay.commit_transaction().await.unwrap();
    assert_eq!(fixture.rows().count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(fixture.row(&key).await.get_i64("created_at_ms").unwrap(), 2);
    fixture.cleanup().await;
}

struct Commit<'a>(&'a mut ClientSession);
impl CommitOperation for Commit<'_> {
    type Error = mongodb::error::Error;
    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0
            .commit_transaction()
            .await
            .map_err(CommitFailure::from)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI replica set"]
async fn outbox_writer_unknown_commit_preserves_attempt_and_origin() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    let uri = std::env::var(FAILPOINT_URI).expect("disposable failpoint replica set required");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let app = format!("fixture-{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let store = OutboxDebtStore::new(&client.database(fixture.db.name()));
    let admin = fixture.db.client().database("admin");
    let mut session = tx(&client).await;
    store
        .upsert_pending(&mut session, &origin, &[channel(1)], 2)
        .await
        .unwrap();
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": {"times": 5},
        "data": {"appName": app, "failCommands": ["commitTransaction"],
        "writeConcernError": {"code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "fixture commit ambiguity"}}}).await.unwrap();
    let outcome = commit_with(&mut Commit(&mut session)).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(matches!(outcome, CommitResolution::Unknown(_)));
    crate::store::test_visibility::majority_barrier(fixture.db.client(), fixture.db.name()).await;
    let key = origin.debt_key(CHANNEL);
    let before = fixture.row(&key).await;
    assert_eq!(before.get_str("op_id").unwrap(), origin.op_id);
    assert_eq!(before.get_i64("op_fence").unwrap(), 7);
    assert_eq!(before.get_i64("attempts").unwrap(), 0);
    let mut replay = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .upsert_pending(&mut replay, &origin, &[channel(1)], 9)
            .await
            .unwrap(),
        [InsertOutcome::Existing(OutboxStatus::Pending)]
    );
    replay.commit_transaction().await.unwrap();
    assert_eq!(fixture.row(&key).await, before);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn outbox_writer_guard_activation_and_clear_are_fenced() {
    guard_activation().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_guard_activates_only_on_rollback_or_preemption() {
    guard_activation().await;
}

async fn guard_activation() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    let guard = fixture.guard(&origin, true).await;
    let mut session = fixture.tx().await;
    let success = Op1SuccessAuthority {
        prepared: prepared(),
    };
    let rollback = Op1RollbackAuthority;
    assert!(matches!(
        fixture
            .store
            .activate_guard(&mut session, &guard, &rollback, 3)
            .await,
        Err(WriterError::Superseded)
    ));
    assert!(matches!(
        fixture
            .store
            .settle_guard(&mut session, &guard, &success)
            .await,
        Err(WriterError::Superseded)
    ));
    fixture
        .transition(
            &mut session,
            &origin,
            "provisioning",
            doc! {"status": "active"},
        )
        .await;
    assert_eq!(
        fixture
            .store
            .settle_guard(&mut session, &guard, &success)
            .await
            .unwrap(),
        GuardOutcome::Applied(OutboxStatus::Settled)
    );
    assert_eq!(
        fixture
            .store
            .settle_guard(&mut session, &guard, &success)
            .await
            .unwrap(),
        GuardOutcome::Existing(OutboxStatus::Settled)
    );
    fixture.transition(&mut session, &origin, "active", doc! {"status": "failed", "owner_slot_released": true, "op_lease.phase": "fencing_rollback"}).await;
    assert!(matches!(
        fixture
            .store
            .activate_guard(&mut session, &guard, &rollback, 3)
            .await,
        Err(WriterError::Superseded)
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(
        fixture
            .row(&guard.debt_key)
            .await
            .get_str("status")
            .unwrap(),
        "guard_pending"
    );
    let mut session = fixture.tx().await;
    fixture.transition(&mut session, &origin, "provisioning", doc! {"status": "failed", "owner_slot_released": true, "op_lease.phase": "fencing_rollback"}).await;
    assert_eq!(
        fixture
            .store
            .activate_guard(&mut session, &guard, &rollback, 3)
            .await
            .unwrap(),
        GuardOutcome::Applied(OutboxStatus::Pending)
    );
    assert_eq!(
        fixture
            .store
            .activate_guard(&mut session, &guard, &rollback, 4)
            .await
            .unwrap(),
        GuardOutcome::Existing(OutboxStatus::Pending)
    );
    session.commit_transaction().await.unwrap();
    assert_eq!(
        fixture
            .row(&guard.debt_key)
            .await
            .get_i64("next_attempt_at_ms")
            .unwrap(),
        3
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn outbox_writer_retire_transfers_mint_with_original_authority() {
    let fixture = Fixture::open().await;
    for (sandbox, reserved) in [("sandbox-a", true), ("sandbox-b", false)] {
        let original = origin(sandbox, 7);
        let guard = fixture.guard(&original, reserved).await;
        let winning = origin(sandbox, 8);
        for commit in [false, true] {
            let mut session = fixture.tx().await;
            assert_eq!(
                preempt_with_fence(
                    &fixture.sandboxes(),
                    &mut session,
                    sandbox,
                    lease(&winning, "retire_sandbox"),
                    doc! {"$set": {"status": "retiring", "owner_slot_released": true}},
                )
                .await
                .unwrap(),
                PreemptionOutcome::Applied { fence: 8 }
            );
            let group = fixture
                .store
                .transfer_mint_guard(&mut session, &guard, &winning, &[known_key()], 3)
                .await
                .unwrap();
            assert_eq!(
                group.debts,
                [debt(&original, CREDENTIAL), debt(&winning, CREDENTIAL)]
            );
            assert_eq!(
                fixture
                    .store
                    .transfer_mint_guard(&mut session, &guard, &winning, &[known_key()], 9)
                    .await
                    .unwrap(),
                group
            );
            assert!(matches!(
                fixture
                    .store
                    .activate_guard(&mut session, &guard, &Op1RollbackAuthority, 4)
                    .await,
                Err(WriterError::StaleFence)
            ));
            if commit {
                session.commit_transaction().await.unwrap();
            } else {
                session.abort_transaction().await.unwrap();
                assert_eq!(
                    fixture
                        .row(&guard.debt_key)
                        .await
                        .get_str("status")
                        .unwrap(),
                    "guard_pending"
                );
                assert!(fixture
                    .rows()
                    .find_one(doc! {"_id": winning.debt_key(CREDENTIAL)})
                    .await
                    .unwrap()
                    .is_none());
            }
        }
        let candidates = fixture
            .store
            .due_in(&[winning.shard_id()], 9, 32)
            .await
            .unwrap();
        let successor = candidates
            .iter()
            .find(|row| row.debt_key == winning.debt_key(CREDENTIAL))
            .unwrap();
        match &successor.payload {
            DebtPayload::Credentials(targets) => assert_eq!(targets.iter().any(|target| matches!(target,
                CredentialTarget::Mint { mint_op_id, .. } if mint_op_id == guard.mint_key.as_str())), reserved),
            other => panic!("unexpected successor {other:?}"),
        }
        let mut session = fixture.tx().await;
        assert!(!fixture
            .store
            .settled_for_owner(&mut session, &winning.owner_id)
            .await
            .unwrap()
            .is_closed());
        session.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_never_reserved_requires_native_mint_guard() {
    let fixture = Fixture::open().await;
    fixture.migrate().await;
    let original = origin("sandbox-never-reserved", 7);
    let guard = fixture.guard(&original, false).await;
    let retire = origin(original.sandbox_id.as_str(), 8);
    let proof = RetirementNoEffectProof {
        evidence_id: "fixture-no-owned-effect".into(),
        kind: HOME,
        owner_id: retire.owner_id.clone(),
        sandbox_id: retire.sandbox_id.clone(),
        op_id: retire.op_id.clone(),
        origin_fence: retire.op_fence,
    };
    let mut session = fixture.tx().await;
    assert_eq!(
        preempt_with_fence(
            &fixture.sandboxes(),
            &mut session,
            retire.sandbox_id.as_str(),
            lease(&retire, "retire_sandbox"),
            doc! {"$set": {
                "status": "retiring", "owner_slot_released": true,
                "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&[proof]).unwrap(),
            }},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied { fence: 8 }
    );
    let credential = fixture
        .store
        .transfer_mint_guard(&mut session, &guard, &retire, &[], 3)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    payable(&fixture, &retire, channel(1)).await;
    let guard_row = fixture.row(&guard.debt_key).await;
    let channel_key = retire.debt_key(CHANNEL);
    fixture.rows().update_one(doc! {"_id": &channel_key}, doc! {"$set": {
        "status": "settled", "guard_resolution": guard_row.get_document("guard_resolution").unwrap().clone(),
    }}).await.unwrap();

    let expected = ExpectedDebtGroups {
        credential: ExpectedDebtGroup::Debts {
            debts: credential.debts,
        },
        channel: ExpectedDebtGroup::Debts {
            debts: vec![debt(&retire, CHANNEL)],
        },
        home: no_effect(),
    };
    let mut session = fixture.tx().await;
    let retirement = fixture
        .store
        .settled_for_fence(&mut session, &retire, &expected)
        .await
        .unwrap();
    let owner = fixture
        .store
        .settled_for_owner(&mut session, &retire.owner_id)
        .await
        .unwrap();
    assert_eq!(retirement.unresolved, std::slice::from_ref(&channel_key));
    assert_eq!(owner.unresolved, std::slice::from_ref(&channel_key));
    session.abort_transaction().await.unwrap();

    fixture
        .rows()
        .update_one(
            doc! {"_id": &channel_key},
            doc! {
                "$set": {"settlement": {"at_ms": 4_i64, "evidence_id": "fixture-channel-receipt"}},
                "$unset": {"guard_resolution": ""},
            },
        )
        .await
        .unwrap();
    for (mint_key, closed) in [
        ("incorrect-mint-key", false),
        (guard.mint_key.as_str(), true),
    ] {
        fixture
            .rows()
            .update_one(
                doc! {"_id": &guard.debt_key},
                doc! {"$set": {"payload.mint_op_id": mint_key}},
            )
            .await
            .unwrap();
        let mut session = fixture.tx().await;
        let retirement = fixture
            .store
            .settled_for_fence(&mut session, &retire, &expected)
            .await
            .unwrap();
        let owner = fixture
            .store
            .settled_for_owner(&mut session, &retire.owner_id)
            .await
            .unwrap();
        assert_eq!(retirement.is_closed(), closed);
        assert_eq!(owner.is_closed(), closed);
        if !closed {
            assert_eq!(retirement.unresolved, std::slice::from_ref(&guard.debt_key));
            assert_eq!(owner.unresolved, std::slice::from_ref(&guard.debt_key));
        }
        session.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_successful_guard_requires_verified_retirement_successor() {
    let fixture = Fixture::open().await;
    let original = origin("sandbox-success", 7);
    let guard = fixture.guard(&original, true).await;
    let winning = origin("sandbox-success", 8);
    let mut session = fixture.tx().await;
    fixture
        .transition(
            &mut session,
            &original,
            "provisioning",
            doc! {"status": "active"},
        )
        .await;
    let success = Op1SuccessAuthority {
        prepared: prepared(),
    };
    fixture
        .store
        .settle_guard(&mut session, &guard, &success)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .settled_for_owner(&mut session, &original.owner_id)
            .await
            .unwrap()
            .unresolved,
        std::slice::from_ref(&guard.debt_key),
    );
    assert_eq!(
        preempt_with_fence(
            &fixture.sandboxes(),
            &mut session,
            winning.sandbox_id.as_str(),
            lease(&winning, "retire_sandbox"),
            doc! {"$set": {"status": "retiring", "owner_slot_released": true}},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied { fence: 8 }
    );
    let group = fixture
        .store
        .transfer_mint_guard(&mut session, &guard, &winning, &[known_key()], 9)
        .await
        .unwrap();
    assert_eq!(
        group.debts,
        [debt(&original, CREDENTIAL), debt(&winning, CREDENTIAL)]
    );
    let open = fixture
        .store
        .settled_for_owner(&mut session, &winning.owner_id)
        .await
        .unwrap();
    assert!(!open.is_closed());
    session.commit_transaction().await.unwrap();
    fixture
        .sandboxes()
        .delete_one(doc! {"_id": original.sandbox_id.as_str()})
        .await
        .unwrap();
    let successor_key = winning.debt_key(CREDENTIAL);
    let successor = fixture.row(&successor_key).await;
    fixture
        .rows()
        .delete_one(doc! {"_id": &successor_key})
        .await
        .unwrap();
    let mut session = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .settled_for_owner(&mut session, &original.owner_id)
            .await
            .unwrap()
            .unresolved,
        std::slice::from_ref(&guard.debt_key),
    );
    session.abort_transaction().await.unwrap();
    fixture.rows().insert_one(successor).await.unwrap();

    let now = fixture.server_ms().await;
    let candidate = fixture
        .store
        .due_in(&[winning.shard_id()], 9, 4)
        .await
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.debt_key == winning.debt_key(CREDENTIAL))
        .unwrap();
    let ClaimOutcome::Claimed(claim) = fixture
        .store
        .claim_in(&candidate, "fixture-member", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("successor debt must be claimable")
    };
    fixture
        .store
        .finish_claim(
            &claim,
            AttemptResult::Settled {
                evidence_id: "fixture-revoke-receipt".into(),
            },
            now,
        )
        .await
        .unwrap();
    let mut session = fixture.tx().await;
    assert!(fixture
        .store
        .settled_for_owner(&mut session, &winning.owner_id)
        .await
        .unwrap()
        .is_closed());
    session.abort_transaction().await.unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn outbox_writer_siblings_share_bucket_without_sharing_key() {
    let fixture = Fixture::open().await;
    let parent = origin("sandbox-a", 9);
    fixture
        .put_parent(&parent, "active", "provision_sandbox")
        .await;
    let mut keys = Vec::new();
    for id in ["agt_fixture_a", "agt_fixture_b"] {
        let mut child = origin("sandbox-a", 7);
        child.resource = DebtResource::Agent(AgentId(id.into()));
        fixture
            .db
            .collection::<Document>("agents")
            .insert_one(doc! {
                "_id": id, "owner": FIXTURE_OWNER, "sandbox_id": "sandbox-a",
                "status": "deleted", "op_lease": lease(&child, "delete_agent"),
            })
            .await
            .unwrap();
        payable(&fixture, &child, channel(1)).await;
        keys.push(child.debt_key(CHANNEL));
        assert_eq!(child.shard_id(), parent.shard_id());
        let mut session = fixture.tx().await;
        child.sandbox_id = SandboxId("sandbox-other".into());
        assert!(matches!(
            fixture
                .store
                .upsert_pending(&mut session, &child, &[channel(1)], 3)
                .await,
            Err(WriterError::Invalid(_))
        ));
        session.abort_transaction().await.unwrap();
    }
    assert_ne!(keys[0], keys[1]);
    assert_eq!(
        fixture
            .store
            .due_in(&[parent.shard_id()], 9, 32)
            .await
            .unwrap()
            .len(),
        2
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_stale_claim_cannot_publish() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    payable(&fixture, &origin, channel(1)).await;
    let bucket = [origin.shard_id()];
    let stale_clock = fixture.server_ms().await;
    let due = fixture.store.due_in(&bucket, stale_clock, 1).await.unwrap();
    let expiry = stale_clock + 750;
    let ClaimOutcome::Claimed(first) = fixture
        .store
        .claim_in(&due[0], "fixture-member", stale_clock, expiry)
        .await
        .unwrap()
    else {
        panic!("first claim")
    };

    let now = fixture.wait_for_server_ms(expiry).await;
    let before = fixture.row(&first.debt_key).await;
    let settled = AttemptResult::Settled {
        evidence_id: "fixture-late-receipt".into(),
    };
    assert_eq!(
        fixture
            .store
            .finish_claim(&first, settled, stale_clock)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(fixture.row(&first.debt_key).await, before);
    assert_eq!(before.get_i64("attempts").unwrap(), 0);

    let due = fixture.store.due_in(&bucket, now, 1).await.unwrap();
    assert_eq!(
        fixture
            .store
            .claim_in(&due[0], "fixture-member", stale_clock, expiry)
            .await
            .unwrap(),
        ClaimOutcome::Superseded
    );
    assert_eq!(fixture.row(&first.debt_key).await, before);
    let ClaimOutcome::Claimed(next) = fixture
        .store
        .claim_in(&due[0], "fixture-member", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("replacement claim")
    };
    assert_eq!(next.revision, first.revision + 1);

    let retry_at = now + 5_000;
    let retry = AttemptResult::Retry {
        next_attempt_at_ms: retry_at,
        error: AttemptError::Unavailable,
    };
    assert_eq!(
        fixture
            .store
            .finish_claim(&first, retry.clone(), stale_clock)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(
        fixture.store.finish_claim(&next, retry, now).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    let row = fixture.row(&next.debt_key).await;
    assert_eq!(row.get_i64("op_fence").unwrap(), 7);
    assert_eq!(row.get_i64("attempts").unwrap(), 1);
    assert_eq!(row.get_i64("next_attempt_at_ms").unwrap(), retry_at);
    assert!(fixture
        .store
        .due_in(&bucket, retry_at - 1, 1)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(fixture.store.inventory(&bucket).await.unwrap()[0].count, 1);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_invalid_payload_isolated_without_blocking_healthy_due_rows() {
    let fixture = Fixture::open().await;
    let invalid = origin("sandbox-invalid", 7);
    fixture
        .put_parent(&invalid, "retiring", "retire_sandbox")
        .await;
    let key = invalid.debt_key(CHANNEL);
    fixture.rows().insert_one(doc! {
        "_id": &key, "debt_key": &key, "resource_kind": "sandbox",
        "resource_id": invalid.sandbox_id.as_str(), "sandbox_id": invalid.sandbox_id.as_str(),
        "owner_id": invalid.owner_id.as_str(), "op_id": &invalid.op_id, "op_fence": 7_i64,
        "kind": CHANNEL.as_str(), "status": "pending", "shard_id": i32::from(invalid.shard_id()),
        "payload": {"targets": "malformed"}, "attempts": 0_i64,
        "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
    }).await.unwrap();
    let historical_key = "fixture-bad-debt-key";
    fixture.rows().insert_one(doc! {
        "_id": historical_key, "debt_key": historical_key, "sandbox_id": invalid.sandbox_id.as_str(),
        "owner_id": invalid.owner_id.as_str(), "op_fence": 6_i64,
        "kind": CREDENTIAL.as_str(), "status": "pending", "shard_id": i32::from(invalid.shard_id()),
        "payload": {"legacy_provider_key_ids": ["fixture-key"]}, "attempts": 0_i64,
        "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
    }).await.unwrap();
    let healthy_id = (0..10_000)
        .map(|index| format!("sandbox-healthy-{index}"))
        .find(|id| sandbox_shard_id(id) == invalid.shard_id())
        .expect("same shard fixture");
    let healthy = origin(&healthy_id, 7);
    fixture
        .put_parent(&healthy, "retiring", "retire_sandbox")
        .await;
    payable(&fixture, &healthy, channel(1)).await;
    let now = fixture.server_ms().await;
    let candidates = fixture
        .store
        .due_in(&[invalid.shard_id()], 2, 32)
        .await
        .unwrap();
    assert_eq!(candidates.len(), 3);
    for (key, error) in [
        (key.as_str(), AttemptError::InvalidPayload),
        (historical_key, AttemptError::InvalidEnvelope),
    ] {
        let invalid_candidate = candidates
            .iter()
            .find(|candidate| candidate.debt_key == key)
            .unwrap();
        assert_eq!(invalid_candidate.payload, DebtPayload::Invalid(error));
        assert!(invalid_candidate
            .effect_key("fixture-action", "fixture-target")
            .is_none());
        let ClaimOutcome::Claimed(claim) = fixture
            .store
            .claim_in(invalid_candidate, "fixture-member", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("invalid row must be isolatable")
        };
        assert!(matches!(
            fixture
                .store
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: "fixture-invalid-settlement".into()
                    },
                    now,
                )
                .await,
            Err(WriterError::Invalid(_))
        ));
        assert_eq!(
            fixture
                .store
                .finish_claim(&claim, AttemptResult::DeadLetter { error }, now)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::DeadLetter)
        );
        let row = fixture.row(key).await;
        assert_eq!(row.get_i64("attempts").unwrap(), 1);
    }
    assert!(fixture
        .store
        .due_in(&[healthy.shard_id()], 2, 32)
        .await
        .unwrap()
        .iter()
        .any(|candidate| candidate.debt_key == healthy.debt_key(CHANNEL)));
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_malformed_native_targets_cannot_dispatch_or_close_gates() {
    let fixture = Fixture::open().await;
    fixture.migrate().await;
    let origin = origin("sandbox-invalid-targets", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    let cases = [
        (
            CREDENTIAL,
            doc! {"targets": [{
                "kind": "key", "provider_identity": "fixture-provider", "provider_key_id": "",
            }]},
        ),
        (CHANNEL, doc! {"targets": []}),
        (
            HOME,
            doc! {
                "allocation_id": "fixture-allocation", "allocation_uid": "fixture-uid",
                "home": {
                    "volume_id": "fixture-volume", "sandbox_id": "sandbox-other",
                    "policy": {
                        "storage_class": "fixture-storage", "capacity_gib": 1,
                        "template_name": "fixture-template", "template_generation": "fixture-generation",
                    },
                },
            },
        ),
    ];
    for (kind, payload) in cases {
        let key = origin.debt_key(kind);
        fixture.rows().insert_one(doc! {
            "_id": &key, "debt_key": &key, "resource_kind": "sandbox",
            "resource_id": origin.sandbox_id.as_str(), "sandbox_id": origin.sandbox_id.as_str(),
            "owner_id": origin.owner_id.as_str(), "op_id": &origin.op_id, "op_fence": 7_i64,
            "kind": kind.as_str(), "status": "pending", "shard_id": i32::from(origin.shard_id()),
            "payload": payload, "attempts": 0_i64, "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
        }).await.unwrap();
    }

    let candidates = fixture
        .store
        .due_in(&[origin.shard_id()], 1, 3)
        .await
        .unwrap();
    assert_eq!(candidates.len(), 3);
    let now = fixture.server_ms().await;
    for candidate in candidates {
        assert_eq!(
            candidate.payload,
            DebtPayload::Invalid(AttemptError::InvalidPayload)
        );
        assert!(candidate
            .effect_key("fixture-action", "fixture-target")
            .is_none());
        let ClaimOutcome::Claimed(claim) = fixture
            .store
            .claim_in(&candidate, "fixture-member", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("invalid payload must be isolatable");
        };
        assert!(matches!(
            fixture
                .store
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: "fixture-receipt".into(),
                    },
                    now
                )
                .await,
            Err(WriterError::Invalid(_))
        ));
    }

    // A malformed historical row can already have an apparent receipt.
    fixture
        .rows()
        .update_many(
            doc! {},
            doc! {"$set": {
                "status": "settled", "settlement": {"at_ms": now, "evidence_id": "fixture-receipt"},
            }, "$unset": {"claim": ""}},
        )
        .await
        .unwrap();
    let group = |kind| ExpectedDebtGroup::Debts {
        debts: vec![debt(&origin, kind)],
    };
    let expected = ExpectedDebtGroups {
        credential: group(CREDENTIAL),
        channel: group(CHANNEL),
        home: group(HOME),
    };
    let mut session = fixture.tx().await;
    let retirement = fixture
        .store
        .settled_for_fence(&mut session, &origin, &expected)
        .await
        .unwrap();
    let owner = fixture
        .store
        .settled_for_owner(&mut session, &origin.owner_id)
        .await
        .unwrap();
    let keys = [CREDENTIAL, CHANNEL, HOME].map(|kind| origin.debt_key(kind));
    assert_eq!(retirement.unresolved, keys);
    assert_eq!(owner.unresolved.len(), keys.len());
    assert!(keys.iter().all(|key| owner.unresolved.contains(key)));
    session.abort_transaction().await.unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_malformed_claims_do_not_starve_a_limit_one_page() {
    let fixture = Fixture::open().await;
    let parent = origin("sandbox-claim-metadata", 9);
    fixture
        .put_parent(&parent, "retiring", "retire_sandbox")
        .await;
    let rows = fixture.rows();
    for (fence, metadata) in [
        (7_i64, doc! {"claim_revision": null}),
        (8_i64, doc! {"claim": {}}),
    ] {
        let source = origin(parent.sandbox_id.as_str(), fence as u64);
        let key = source.debt_key(CREDENTIAL);
        let mut row = doc! {
            "_id": &key, "debt_key": &key, "sandbox_id": source.sandbox_id.as_str(),
            "owner_id": source.owner_id.as_str(), "op_fence": fence,
            "kind": CREDENTIAL.as_str(), "status": "pending", "shard_id": i32::from(source.shard_id()),
            "payload": {"legacy_provider_key_ids": ["fixture-key"]}, "attempts": 0_i64,
            "next_attempt_at_ms": fence - 9, "created_at_ms": 1_i64,
        };
        row.extend(metadata);
        rows.insert_one(row).await.unwrap();
    }
    payable(&fixture, &parent, channel(1)).await;
    let buckets = [parent.shard_id()];
    let now = fixture.server_ms().await;
    for fence in [7_u64, 8] {
        let page = fixture.store.due_in(&buckets, now, 1).await.unwrap();
        let [candidate] = page.as_slice() else {
            panic!("expected one due row")
        };
        assert_eq!(candidate.origin_fence, Some(fence));
        assert_eq!(
            candidate.payload,
            DebtPayload::Invalid(AttemptError::InvalidEnvelope)
        );
        assert!(candidate.effect_key("revoke", "fixture-key").is_none());

        if fence == 8 {
            // Keep the replacement eligible by time so the exact stored
            // value predicate, rather than the expiry check, refuses reuse.
            rows.update_one(
                doc! {"_id": &candidate.debt_key},
                doc! {"$set": {"claim": {"member": "other-member", "expires_at_ms": now - 1}, "claim_revision": 4_i64}},
            ).await.unwrap();
            assert_eq!(
                fixture
                    .store
                    .claim_in(candidate, "fixture-member", now, now + 60_000)
                    .await
                    .unwrap(),
                ClaimOutcome::Superseded
            );
            let preserved = fixture.row(&candidate.debt_key).await;
            assert_eq!(preserved.get_i64("claim_revision").unwrap(), 4);
            assert_eq!(
                preserved
                    .get_document("claim")
                    .unwrap()
                    .get_str("member")
                    .unwrap(),
                "other-member"
            );
            rows.update_one(
                doc! {"_id": &candidate.debt_key},
                doc! {"$set": {"claim": {}}, "$unset": {"claim_revision": ""}},
            )
            .await
            .unwrap();
        }
        let ClaimOutcome::Claimed(claim) = fixture
            .store
            .claim_in(candidate, "fixture-member", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("malformed claim metadata must be isolatable")
        };
        assert_eq!(
            fixture
                .store
                .finish_claim(
                    &claim,
                    AttemptResult::DeadLetter {
                        error: AttemptError::InvalidEnvelope
                    },
                    now,
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::DeadLetter)
        );
    }
    let page = fixture.store.due_in(&buckets, now, 1).await.unwrap();
    let [healthy] = page.as_slice() else {
        panic!("healthy debt must be discoverable")
    };
    assert_eq!(healthy.debt_key, parent.debt_key(CHANNEL));
    assert!(matches!(healthy.payload, DebtPayload::Channels(_)));
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_quota_offset_acknowledges_ten_deliveries_once() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    for index in 0..10 {
        let mut session = fixture.tx().await;
        fixture
            .db
            .collection::<Document>("sandbox_admissions")
            .update_one(doc! {"_id": FIXTURE_OWNER}, doc! {"$inc": {"fence": 1_i64}})
            .upsert(true)
            .session(&mut session)
            .await
            .unwrap();
        assert_eq!(
            fixture
                .store
                .offset_quota_release(&mut session, &origin.owner_id)
                .await
                .unwrap(),
            u64::from(index == 0)
        );
        session.commit_transaction().await.unwrap();
    }
    let row = fixture
        .sandboxes()
        .find_one(doc! {"_id": "sandbox-a"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("quota_release_acknowledgement")
            .unwrap()
            .get_i64("origin_fence")
            .unwrap(),
        7
    );
    assert!(row.get_bool("owner_slot_released").unwrap());
    assert_eq!(fixture.rows().count_documents(doc! {}).await.unwrap(), 0);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_exact_retire_group_requires_every_key_settled() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-a", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    let proof = RetirementNoEffectProof {
        evidence_id: "fixture-no-owned-effect".into(),
        kind: HOME,
        owner_id: origin.owner_id.clone(),
        sandbox_id: origin.sandbox_id.clone(),
        op_id: origin.op_id.clone(),
        origin_fence: origin.op_fence,
    };
    fixture.sandboxes().update_one(
        doc! {"_id": origin.sandbox_id.as_str()},
        doc! {"$set": {"retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&vec![proof]).unwrap()}},
    ).await.unwrap();
    let channel = channel(1);
    let expected = ExpectedDebtGroups {
        credential: ExpectedDebtGroup::Debts {
            debts: vec![debt(&origin, CREDENTIAL)],
        },
        channel: ExpectedDebtGroup::Debts {
            debts: vec![debt(&origin, CHANNEL)],
        },
        home: no_effect(),
    };
    payable(&fixture, &origin, channel).await;
    let mut session = fixture.tx().await;
    let open = fixture
        .store
        .settled_for_fence(&mut session, &origin, &expected)
        .await
        .unwrap();
    assert_eq!(open.missing, [origin.debt_key(CREDENTIAL)]);
    assert_eq!(open.unresolved, [origin.debt_key(CHANNEL)]);
    session.abort_transaction().await.unwrap();
    payable(
        &fixture,
        &origin,
        PendingIntent::CredentialRevoke(vec![known_key()]),
    )
    .await;
    let now = fixture.server_ms().await;
    for candidate in fixture
        .store
        .due_in(&[origin.shard_id()], 3, 2)
        .await
        .unwrap()
    {
        let ClaimOutcome::Claimed(claim) = fixture
            .store
            .claim_in(&candidate, "fixture-member", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("expected claim")
        };
        assert_eq!(
            fixture
                .store
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: "fixture-receipt".into()
                    },
                    now
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
    }
    let mut session = fixture.tx().await;
    assert!(fixture
        .store
        .settled_for_fence(&mut session, &origin, &expected)
        .await
        .unwrap()
        .is_closed());
    session.abort_transaction().await.unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_no_effect_requires_every_scoped_retirement_proof() {
    let fixture = Fixture::open().await;
    let origin = origin("sandbox-no-effects", 7);
    fixture
        .put_parent(&origin, "retiring", "retire_sandbox")
        .await;
    let kinds = [CREDENTIAL, CHANNEL, HOME];
    let ids = kinds.map(|kind| format!("fixture-proof-{}", kind.as_str()));
    let group = |index: usize| ExpectedDebtGroup::NoEffect {
        evidence_id: ids[index].clone(),
    };
    let expected = ExpectedDebtGroups {
        credential: group(0),
        channel: group(1),
        home: group(2),
    };
    let proofs = kinds
        .into_iter()
        .zip(&ids)
        .map(|(kind, id)| RetirementNoEffectProof {
            evidence_id: id.clone(),
            kind,
            owner_id: origin.owner_id.clone(),
            sandbox_id: origin.sandbox_id.clone(),
            op_id: origin.op_id.clone(),
            origin_fence: origin.op_fence,
        })
        .collect::<Vec<_>>();

    let mut session = fixture.tx().await;
    let missing = fixture
        .store
        .settled_for_fence(&mut session, &origin, &expected)
        .await
        .unwrap();
    assert_eq!(missing.missing, ids);
    assert!(missing.unresolved.is_empty());
    session.abort_transaction().await.unwrap();

    let mut wrong = proofs.clone();
    wrong[0].owner_id = SubjectId::new("another-owner");
    wrong[1].origin_fence -= 1;
    wrong[2].op_id = "another-retirement".into();
    for (proofs, closed) in [(wrong, false), (proofs, true)] {
        let mut session = fixture.tx().await;
        fixture.transition(&mut session, &origin, "retiring", doc! {
            "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&proofs).unwrap(),
        }).await;
        let gate = fixture
            .store
            .settled_for_fence(&mut session, &origin, &expected)
            .await
            .unwrap();
        assert_eq!(gate.is_closed(), closed);
        assert!(gate.missing.is_empty());
        if !closed {
            assert_eq!(gate.unresolved, ids);
        }
        session.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_migrated_home_requires_original_allocation_evidence() {
    let fixture = Fixture::open().await;
    fixture.migrate().await;
    let retire = origin("sandbox-migrated-home", 8);
    fixture
        .put_parent(&retire, "retiring", "retire_sandbox")
        .await;
    let proofs = [CREDENTIAL, CHANNEL].map(|kind| RetirementNoEffectProof {
        evidence_id: "fixture-no-owned-effect".into(),
        kind,
        owner_id: retire.owner_id.clone(),
        sandbox_id: retire.sandbox_id.clone(),
        op_id: retire.op_id.clone(),
        origin_fence: retire.op_fence,
    });
    fixture
        .sandboxes()
        .update_one(
            doc! {"_id": retire.sandbox_id.as_str()},
            doc! {"$set": {
                "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&proofs).unwrap(),
            }},
        )
        .await
        .unwrap();
    let key = migration::debt_key(retire.sandbox_id.as_str(), HOME.as_str(), 7);
    fixture
        .rows()
        .insert_one(doc! {
            "_id": &key, "debt_key": &key, "sandbox_id": retire.sandbox_id.as_str(),
            "owner_id": retire.owner_id.as_str(), "op_fence": 7_i64, "kind": HOME.as_str(),
            "shard_id": i32::from(retire.shard_id()), "status": "pending", "payload": {},
            "attempts": 0_i64, "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
        })
        .await
        .unwrap();

    let groups = ExpectedDebtGroups {
        credential: no_effect(),
        channel: no_effect(),
        home: ExpectedDebtGroup::Debts {
            debts: vec![DebtRef {
                key: key.clone(),
                kind: HOME,
                origin_fence: 7,
            }],
        },
    };
    fn replace(payload: &mut Document, path: &str, value: &str) {
        let (field, remaining) = path.split_once('.').unwrap_or((path, ""));
        if remaining.is_empty() {
            payload.insert(field, value);
        } else {
            replace(payload.get_document_mut(field).unwrap(), remaining, value);
        }
    }

    let scope =
        layer3_adapter::HomeVolumeScope::from_authority("fixture-store", &["fixture-scope"])
            .unwrap();
    let home_request = layer3_adapter::HomeVolumeRequest {
        volume_id: "fixture-volume".into(),
        sandbox_id: retire.sandbox_id.to_string(),
        policy: layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
        scope: Some(scope.clone()),
    };
    let mut request = mongodb::bson::serialize_to_document(&home_request).unwrap();
    let request_digest = home_request.computed_sha256();
    request.extend(doc! {
        "owner": FIXTURE_OWNER, "storage_reference": "fixture-home",
        "storage_generation": "fixture-generation", "request_sha256": &request_digest,
    });
    let complete = doc! {
        "legacy_home": {
            "request": &request,
            "receipt": {"volume_id": "fixture-volume", "sandbox_id": retire.sandbox_id.as_str(),
                "owner_id": FIXTURE_OWNER, "request_sha256": &request_digest,
                "scope": mongodb::bson::serialize_to_bson(&scope).unwrap(),
                "storage_reference": "fixture-home", "storage_generation": "fixture-generation"},
        },
        "home_pvc": "fixture-home",
    };
    let mut cases = vec![
        ("empty payload", doc! {}, false),
        ("home request and receipt agree", complete.clone(), true),
        (
            "U4b runtime only",
            doc! {"legacy_runtime": {
                "runtime_id": "fixture-runtime", "runtime_version": "fixture-image",
                "provision_generation": 2_i64, "bound_at": "2026-01-01T00:00:00Z",
            }},
            true,
        ),
        (
            "U4b reservation only",
            doc! {"legacy_runtime_provision": {
                "operation_id": "fixture-provision", "generation": 3_i64,
            }},
            true,
        ),
    ];
    for (field, contradictory_value) in [
        ("legacy_home.request.sandbox_id", "sandbox-foreign"),
        ("legacy_home.receipt.sandbox_id", "sandbox-foreign"),
        ("legacy_home.request.owner", "owner-foreign"),
        ("legacy_home.receipt.owner_id", "owner-foreign"),
        ("legacy_home.receipt.volume_id", "volume-foreign"),
        ("legacy_home.receipt.storage_reference", "home-foreign"),
        ("home_pvc", "home-foreign"),
        (
            "legacy_home.receipt.storage_generation",
            "generation-foreign",
        ),
        ("legacy_home.receipt.scope", "scope-foreign"),
        ("legacy_home.receipt.request_sha256", "digest-foreign"),
    ] {
        let mut payload = complete.clone();
        replace(&mut payload, field, contradictory_value);
        cases.push((field, payload, false));
    }
    let mut false_digest = complete;
    let invalid_digest = "b".repeat(64);
    replace(
        &mut false_digest,
        "legacy_home.request.request_sha256",
        &invalid_digest,
    );
    replace(
        &mut false_digest,
        "legacy_home.receipt.request_sha256",
        &invalid_digest,
    );
    cases.push((
        "both digests contradict canonical request",
        false_digest,
        false,
    ));

    let native_request = layer3_adapter::HomeVolumeRequest {
        policy: layer3_adapter::HomeVolumePolicy {
            mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
            template_name: String::new(),
            template_generation: String::new(),
            ..home_request.policy.clone()
        },
        ..home_request
    };
    let home = mongodb::bson::serialize_to_document(&native_request).unwrap();
    let claim_request = doc! {
        "home": &home, "runtime_generation": 7_i64,
        "pool": {
            "name": "fixture-pool", "uid": "pool-uid", "template_name": "fixture-template",
            "template_uid": "template-uid", "config_sha256": "c".repeat(64),
            "spec": {"image": {"uri": "fixture-image", "labels": {}},
                "cpu_millis": 1, "memory_mib": 1, "home": home.get_document("policy").unwrap()},
            "pod_policy": {"service_account": "fixture-runtime", "image_pull_secrets": []},
        },
    };
    let claim = doc! {"request": &claim_request, "name": "fixture-claim", "uid": "claim-uid",
    "resource_version": "1", "sandbox_name": "fixture-member"};
    let native = doc! {
        "home_pvc": "home-fixture-member",
        "legacy_home": {"request": &home,
            "native_pool": {"request": &claim_request, "claim": &claim,
                "cleanup": {"request": &claim_request, "claim": &claim,
                    "members": [{"name": "fixture-member", "uid": "member-uid", "pvc_uid": "fixture-pvc"}]}},
            "receipt": {"volume_id": "fixture-volume", "request_sha256": native_request.computed_sha256(),
                "storage_reference": "home-fixture-member", "storage_generation": "fixture-pvc",
                "native_authority": {"claim": &claim, "sandbox_uid": "member-uid", "pvc_uid": "fixture-pvc"}},
        },
    };
    cases.push((
        "native request, pool, claim and receipt agree",
        native.clone(),
        true,
    ));
    for (field, contradictory_value) in [
        (
            "legacy_home.native_pool.request.home.volume_id",
            "volume-foreign",
        ),
        ("legacy_home.native_pool.cleanup.claim.uid", "claim-foreign"),
        (
            "legacy_home.receipt.native_authority.claim.uid",
            "claim-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.name",
            "claim-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.sandbox_name",
            "member-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.request.home.scope",
            "scope-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.request.pool.uid",
            "pool-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.pvc_uid",
            "pvc-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.sandbox_uid",
            "member-foreign",
        ),
    ] {
        let mut payload = native.clone();
        replace(&mut payload, field, contradictory_value);
        cases.push((field, payload, false));
    }

    for (case, payload, valid) in cases {
        fixture.rows().update_one(doc! {"_id": &key}, doc! {
            "$set": {"status": "pending", "payload": &payload}, "$unset": {"settlement": ""},
        }).await.unwrap();
        let candidates = fixture
            .store
            .due_in(&[retire.shard_id()], 1, 1)
            .await
            .unwrap();
        let expected = if valid {
            DebtPayload::MigratedHome(payload)
        } else {
            DebtPayload::Invalid(AttemptError::InvalidPayload)
        };
        assert_eq!(candidates[0].payload, expected, "{case}");
        fixture.rows().update_one(doc! {"_id": &key}, doc! {"$set": {
            "status": "settled", "settlement": {"at_ms": 2_i64, "evidence_id": "fixture-receipt"},
        }}).await.unwrap();

        let mut session = fixture.tx().await;
        let retirement = fixture
            .store
            .settled_for_fence(&mut session, &retire, &groups)
            .await
            .unwrap();
        let owner = fixture
            .store
            .settled_for_owner(&mut session, &retire.owner_id)
            .await
            .unwrap();
        assert_eq!(retirement.is_closed(), valid, "{case}");
        assert_eq!(owner, retirement, "{case}");
        if !valid {
            assert_eq!(retirement.unresolved, std::slice::from_ref(&key));
        }
        session.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_migration_and_producer_rows_share_schema_keys_and_shards() {
    migration_roundtrip().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn outbox_writer_reads_u4_rows_after_majority_commit() {
    migration_roundtrip().await;
}

async fn migration_roundtrip() {
    let fixture = Fixture::open().await;
    for (id, with_key) in [
        ("legacy-prepared", true),
        ("legacy-key-only", true),
        ("legacy-unknown", false),
    ] {
        let step = if id == "legacy-key-only" {
            "deliver_initial_credential"
        } else {
            "mint_initial_credential"
        };
        let credential = if with_key {
            doc! {"current": {"provider_key_id": "fixture-key"}}
        } else {
            doc! {}
        };
        fixture.sandboxes().insert_one(doc! {
            "_id": id, "status": "installing", "owner": FIXTURE_OWNER, "revision": 4_i64,
            "work_pending": true, "retired_at": null, "record": {
                "id": id, "owner": FIXTURE_OWNER, "status": "installing", "revision": 4_i64,
                "work": {"step": {"kind": step}, "next_fence": 7_i64, "lease": {"fence": 6_i64}},
                "credential": credential,
                "lifecycle": {"home": {"request": {"sandbox_id": id, "volume_id": "fixture-volume"},
                    "receipt": {"storage_reference": "fixture-home"}}},
            },
        }).await.unwrap();
    }
    fixture.db.collection::<Document>("sandbox_credential_issuance").insert_one(doc! {
        "_id": "legacy-prepared", "record": {"sandbox_id": "legacy-prepared", "owner": FIXTURE_OWNER,
        "operation_id": "fixture-original-mint", "identity": {"kind": "prepared",
        "provider_identity": "fixture-provider", "request_digest": "a".repeat(64)}},
    }).await.unwrap();
    fixture.migrate().await;
    let mut buckets = Vec::new();
    for id in ["legacy-prepared", "legacy-key-only", "legacy-unknown"] {
        buckets.push(sandbox_shard_id(id));
        let row = fixture
            .row(&migration::debt_key(id, CREDENTIAL.as_str(), 7))
            .await;
        assert_eq!(
            row.get_i32("shard_id").unwrap(),
            i32::from(sandbox_shard_id(id))
        );
        assert!(!row.contains_key("op_id"));
    }
    let candidates = fixture.store.due_in(&buckets, i64::MAX, 32).await.unwrap();
    assert_eq!(candidates.len(), 6);
    for row in &candidates {
        match (&row.payload, row.sandbox_id.as_str()) {
            (
                DebtPayload::MigratedCredential {
                    mint: Some(CredentialTarget::Mint { mint_op_id, .. }),
                    key_ids,
                    unobserved: false,
                },
                "legacy-prepared",
            ) => {
                assert_eq!(mint_op_id, "fixture-original-mint");
                assert_eq!(key_ids, &["fixture-key"]);
            }
            (
                DebtPayload::MigratedCredential {
                    mint: None,
                    key_ids,
                    unobserved: false,
                },
                "legacy-key-only",
            ) => assert_eq!(key_ids, &["fixture-key"]),
            (
                DebtPayload::MigratedCredential {
                    mint: None,
                    key_ids,
                    unobserved: true,
                },
                "legacy-unknown",
            ) => assert!(key_ids.is_empty()),
            (DebtPayload::MigratedHome(payload), _) => {
                assert_eq!(payload.get_str("home_pvc").unwrap(), "fixture-home")
            }
            other => panic!("unexpected migration evidence {other:?}"),
        }
        assert!(row.origin.is_none());
    }
    let native = origin("sandbox-native", 7);
    fixture
        .put_parent(&native, "retiring", "retire_sandbox")
        .await;
    payable(
        &fixture,
        &native,
        PendingIntent::CredentialRevoke(vec![known_key()]),
    )
    .await;
    assert_eq!(
        native.debt_key(CREDENTIAL),
        migration::debt_key("sandbox-native", CREDENTIAL.as_str(), 7)
    );
    fixture
        .sandboxes()
        .delete_one(doc! {"_id": "legacy-unknown"})
        .await
        .unwrap();
    let mut session = fixture.tx().await;
    let gate = fixture
        .store
        .settled_for_owner(&mut session, &native.owner_id)
        .await
        .unwrap();
    assert!(gate.unresolved.contains(&migration::debt_key(
        "legacy-unknown",
        CREDENTIAL.as_str(),
        7
    )));
    session.abort_transaction().await.unwrap();
    fixture.cleanup().await;
}
