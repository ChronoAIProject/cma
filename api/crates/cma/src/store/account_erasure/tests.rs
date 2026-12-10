use super::*;
use mongodb::{
    bson::{doc, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};
use std::sync::{Arc, Mutex};

pub(super) async fn once(
    db: &Database,
    subject: &SubjectId,
    inventory: &ErasureInventory,
    now: &str,
) -> Result<Batch, Error> {
    super::erase_records(
        db,
        &[Target { subject, inventory }],
        &mut Cursor::default(),
        now,
    )
    .await
}

pub(super) const NOW: &str = "2026-11-14T00:00:00Z";
pub(super) async fn database() -> Database {
    Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap()
        .database(&format!("cma_erasure_{}", uuid::Uuid::new_v4().simple()))
}
pub(super) async fn put(db: &Database, collection: &str, row: Document) {
    db.collection::<Document>(collection)
        .insert_one(row)
        .await
        .unwrap();
}
pub(super) async fn count(db: &Database, collection: &str) -> u64 {
    db.collection::<Document>(collection)
        .count_documents(doc! {})
        .await
        .unwrap()
}

pub(super) async fn migrate_outbox_fixture() -> Database {
    use cma_service_migrations::{atomic_lifecycle, Release, Runner};
    use futures_util::TryStreamExt;

    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("erasure_migration_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let operator = migration_fixture_user(
        &db,
        &uri,
        "d5-operator",
        cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER),
    )
    .await;
    atomic_lifecycle::runner(&operator)
        .await
        .unwrap()
        .activate("Drained fixture writers")
        .await
        .unwrap();
    let migrator = migration_fixture_user(
        &db,
        &uri,
        "d5-migrator",
        atomic_lifecycle::role(&name, true),
    )
    .await;
    let runner = atomic_lifecycle::runner(&migrator).await.unwrap();
    let manifest = runner.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
    let digest = "b".repeat(64);
    let image = format!("ghcr.io/fixture/cma-agent-manager@sha256:{digest}");
    let source = "a".repeat(40);
    let release = || Release {
        source: &source,
        image: &image,
    };
    atomic_lifecycle::apply(&runner, &manifest.checksum(), release())
        .await
        .unwrap();
    let ledger = db.collection::<Document>(atomic_lifecycle::LEDGER);
    let convergence = doc! {"_id": format!("completed:{}", manifest.id)};
    let original_receipt = ledger.find_one(convergence.clone()).await.unwrap().unwrap();
    let plan = runner.plan_outbox_owner_index().await.unwrap();
    assert_eq!(plan["postcondition_ready"], false);
    let index_manifest = runner
        .manifest(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)
        .unwrap();
    let checksum = index_manifest.checksum();
    let applied = runner
        .apply_outbox_owner_index(&checksum, release())
        .await
        .unwrap();
    assert_eq!(applied["outcome"], "completed");
    let replay = runner
        .apply_outbox_owner_index(&checksum, release())
        .await
        .unwrap();
    assert_eq!(replay["outcome"], "already_completed");
    assert_eq!(
        ledger.find_one(convergence).await.unwrap(),
        Some(original_receipt)
    );
    let debts = db.collection::<Document>(atomic_lifecycle::OUTBOX_DEBTS);
    let mut indexes = debts.list_indexes().await.unwrap();
    while let Some(index) = indexes.try_next().await.unwrap() {
        if index
            .keys
            .keys()
            .map(String::as_str)
            .eq(["owner_id", "_id"])
            && index.keys == doc! {"owner_id": 1, "_id": 1}
            && !index.options.as_ref().is_some_and(|options| {
                options.sparse == Some(true)
                    || options.hidden == Some(true)
                    || options.partial_filter_expression.is_some()
            })
        {
            return db;
        }
    }
    panic!("the migration must install the full owner index before account erasure runs");
}

async fn migration_fixture_user(db: &Database, uri: &str, user: &str, role: Document) -> Database {
    let role_name = role.get_str("createRole").unwrap().to_owned();
    db.run_command(role).await.unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    db.run_command(doc! {"createUser": user, "pwd": &password, "roles": [role_name]})
        .await
        .unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.credential = Some(
        mongodb::options::Credential::builder()
            .username(user.to_owned())
            .password(password)
            .source(db.name().to_owned())
            .build(),
    );
    Client::with_options(options).unwrap().database(db.name())
}

pub(super) async fn sandbox(db: &Database, owner: &str, id: &str) {
    let mut sandbox = crate::store::sandbox_mongo_integration_tests::sandbox(id);
    sandbox.owner = SubjectId::new(owner);
    sandbox.status = layer2_core::sandbox::SandboxStatus::Retired;
    sandbox.retired_at = Some(NOW.into());
    sandbox.purge_after = Some(NOW.into());
    sandbox.runtime = None;
    sandbox.credential.current = None;
    sandbox.credential.delivered = false;
    idle_fixture_sandbox(&mut sandbox);
    put(
        db,
        "sandboxes",
        crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap(),
    )
    .await;
}

pub(super) fn idle_fixture_sandbox(sandbox: &mut layer2_core::sandbox::Sandbox) {
    sandbox.work = layer2_core::sandbox::SandboxWorkState::settled(NOW.into());
}

pub(super) fn retain_workspace_fixture_runtime(sandbox: &mut layer2_core::sandbox::Sandbox) {
    sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    sandbox.lifecycle.home = Some(Box::new(
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
            &sandbox.id,
        ),
    ));
}

pub(super) async fn seed_active_workspace_parent(
    store: &crate::store::MongoSandboxStore,
    parent: &mut layer2_core::sandbox::Sandbox,
) {
    retain_workspace_fixture_runtime(parent);
    let mut row = crate::store::sandboxes::sandbox_document(parent, 0).unwrap();
    row.insert(
        "shard_id",
        i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
    );
    store.sandboxes.insert_one(row).await.unwrap();
}

pub(super) async fn seed_admitted_provisioning_parent(
    db: &Database,
    parent: &mut layer2_core::sandbox::Sandbox,
) {
    use layer2_core::{
        profiles::{WorkspaceProfileSnapshot, WorkspaceProfileStore},
        sandbox::{
            lifecycle::{ActiveOpLease, MajorOpKind},
            store::{SandboxAdmission, SandboxAdmissionName},
            SandboxOrigin, SandboxStatus,
        },
    };
    use mongodb::bson::{serialize_to_document, DateTime};

    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "fixture-profile-bootstrap".into(),
    };
    parent.status = SandboxStatus::Provisioning;
    retain_workspace_fixture_runtime(parent);
    idle_fixture_sandbox(parent);

    // Start after admission and runtime binding, before the Create operation
    // finishes. Persist the initial Workspace reservation with the lease.
    let admission = SandboxAdmission::new(
        parent.clone(),
        SandboxAdmissionName::Exact(parent.name.clone()),
        4,
        parent.created_at.clone(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        None,
        format!("create:{}", parent.id),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let mut row = crate::store::sandboxes::admitted_sandbox_document(
        parent,
        0,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    let reference = parent.profile.content.workspace_profiles.first().unwrap();
    let revision = crate::store::MongoProfileStore::handles(db)
        .workspace_profile_revision(&reference.id, reference.revision)
        .await
        .unwrap()
        .unwrap();
    let workspace_id = lease
        .effect_keys(parent.id.as_str())
        .bootstrap_workspace_id(0);
    row.extend(doc! {
        "op_lease": serialize_to_document(&lease).unwrap(),
        "op_create_workspace": {
            "id": workspace_id.as_str(),
            "profile": serialize_to_document(&WorkspaceProfileSnapshot::from(&revision)).unwrap(),
        },
        "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
        "owner_epoch": 1_i64,
    });
    parent.hydrate_operation_lease(Some(lease));
    put(db, "sandboxes", row).await;
}

pub(super) async fn publish_fixture_workspace_ready(
    store: &crate::store::MongoSandboxStore,
    parent: &layer2_core::sandbox::Sandbox,
    id: &layer2_core::WorkspaceId,
) -> layer2_core::sandbox::Workspace {
    use layer2_core::sandbox::store::{
        ClaimedWork, SandboxStore, WorkAuthority, WorkspaceStore, WorkspaceWorkerStore,
        WORK_LEASE_SECONDS,
    };
    use std::time::{Duration, SystemTime};

    let current = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(current.owner, parent.owner);
    let parent = &current;
    let begun = tokio::time::Instant::now();
    let clock = SystemTime::now();
    let now = layer2_core::rfc3339_at(clock);
    let expires = layer2_core::rfc3339_at(clock + Duration::from_secs(WORK_LEASE_SECONDS));
    let claimed = store
        .claim_workspace_work(id, "fixture-workspace-worker", now.clone(), expires.clone())
        .await
        .unwrap()
        .unwrap();
    let authority = WorkAuthority::new(ClaimedWork::Workspace(Box::new(claimed.clone())), begun)
        .with_parent(parent.clone())
        .unwrap();
    let published = store
        .scope_workspace_publication(Box::pin(authority.run(
            async {
                let (lease, _) = store.workspace_operation(&claimed).await?;
                store
                    .pin_workspace_effect_target(&claimed, &lease, parent, &[])
                    .await?;
                let mut initialized = claimed.clone();
                initialized.record_resolved_commit("a".repeat(40)).unwrap();
                let ready = store
                    .publish_workspace_initialization(&claimed, parent, &lease, initialized, &now)
                    .await?;
                Ok(ready.status == layer2_core::sandbox::WorkspaceStatus::Ready)
            },
            || store.renew_workspace_authority(&claimed, &now, &expires),
        )))
        .await
        .unwrap();
    assert!(published);
    store.get_workspace(id).await.unwrap().unwrap()
}

pub(in crate::store) async fn drain(
    db: &Database,
    owner: &str,
    inventory: &mut ErasureInventory,
) -> BTreeMap<String, u64> {
    try_drain(
        db,
        owner,
        inventory,
        TransactionDrainQualification::fixture(),
    )
    .await
    .unwrap()
}

pub(in crate::store) async fn try_drain_execution(
    db: &Database,
    owner: &str,
    inventory: &mut ErasureInventory,
    qualified: bool,
) -> Result<BTreeMap<String, u64>, Error> {
    let mut qualification = TransactionDrainQualification::fixture();
    if qualified {
        qualification = qualification.with_execution_erasure([2; 32]).unwrap();
    }
    try_drain(db, owner, inventory, qualification).await
}

async fn try_drain(
    db: &Database,
    owner: &str,
    inventory: &mut ErasureInventory,
    qualification: TransactionDrainQualification,
) -> Result<BTreeMap<String, u64>, Error> {
    let mut counts = BTreeMap::new();
    let mut cursor = Cursor::default();
    for _ in 0..2000 {
        let subject = SubjectId::new(owner);
        let batch = super::erase_records_for_test(
            db,
            &[Target {
                subject: &subject,
                inventory,
            }],
            &mut cursor,
            NOW,
            qualification,
        )
        .await?;
        acknowledge_test_batch(inventory, &batch, owner);
        for (collection, count) in batch.deleted {
            *counts.entry(collection).or_default() += count;
        }
        if !batch.has_more {
            return Ok(counts);
        }
    }
    panic!("erasure failed to finish within its bounded batch budget");
}

pub(in crate::store) fn acknowledge_test_batch(
    inventory: &mut ErasureInventory,
    batch: &Batch,
    owner: &str,
) {
    super::progress::acknowledge(inventory, batch, owner);
    for id in batch.pending_key_ids.get(owner).into_iter().flatten() {
        if !inventory.pending_key_ids.contains(id) {
            inventory.pending_key_ids.push(id.clone());
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_created_after_inventory_is_still_erased() {
    let db = database().await;
    sandbox(&db, "a", "sbx_a").await;
    put(
        &db,
        "agents",
        doc! {"_id":"agt_late", "sandbox_id":"sbx_a", "owner":"a"},
    )
    .await;
    put(
        &db,
        "agent_log",
        doc! {"_id":"late-log", "agent_id":"agt_late"},
    )
    .await;
    drain(&db, "a", &mut ErasureInventory::default()).await;
    assert_eq!(count(&db, "agent_log").await, 0);
    assert_eq!(count(&db, "agents").await, 0);
    assert_eq!(count(&db, "sandboxes").await, 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn pending_billing_delivery_blocks() {
    let db = database().await;
    sandbox(&db, "a", "sbx_a").await;
    put(&db, "sandbox_billing_state", doc! {"_id":"sbx_a", "sandbox_id":"sbx_a", "owner_id":"a", "pending":{"request_id":"pending"},"windows":[]}).await;
    put(&db, "sandbox_usage", doc! {"_id":"sbx_a", "owner":"a"}).await;
    assert!(matches!(
        once(&db, &SubjectId::new("a"), &ErasureInventory::default(), NOW).await,
        Err(Error::Blocked(AttributedBlock {
            reason: ErasureBlock::BillingSettlementPending,
            ..
        }))
    ));
    assert_eq!(count(&db, "sandbox_usage").await, 1);
    assert_eq!(count(&db, "sandbox_billing_state").await, 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn proven_absent_collection_with_owner_rows_blocks() {
    let db = database().await;
    put(
        &db,
        "bridge_definitions",
        doc! {"_id":"legacy", "owner":"a"},
    )
    .await;
    let foreign = doc! {"_id":"legacy_other", "owner":"b"};
    put(&db, "bridge_definitions", foreign.clone()).await;
    let subject = SubjectId::new("a");
    let inventory = ErasureInventory::default();
    let mut cursor = Cursor::default();
    let targets = [Target {
        subject: &subject,
        inventory: &inventory,
    }];
    let first = erase_records(&db, &targets, &mut cursor, NOW)
        .await
        .unwrap();
    assert!(first.has_more && first.deleted.is_empty() && first.redacted.is_empty());
    assert_eq!(count(&db, "bridge_definitions").await, 2);
    let mut rejection = None;
    for _ in 0..300 {
        match erase_records(&db, &targets, &mut cursor, NOW).await {
            Ok(batch) => {
                assert!(
                    batch.has_more,
                    "unsupported residue must never complete silently"
                );
                assert!(batch.deleted.is_empty() && batch.redacted.is_empty());
                assert_eq!(count(&db, "bridge_definitions").await, 2);
            }
            Err(error) => {
                rejection = Some(error);
                break;
            }
        }
    }
    match rejection.expect("resumable discovery must reach the residue check") {
        Error::Blocked(AttributedBlock {
            subject_hash,
            reason: ErasureBlock::UnsupportedResidue { collection },
        }) => {
            assert_eq!(collection, "bridge_definitions");
            assert_eq!(
                subject_hash,
                layer2_core::account_deletion::subject_hash(&subject)
            );
        }
        error => panic!("unexpected residue result: {error:?}"),
    }
    assert_eq!(count(&db, "bridge_definitions").await, 2);
    db.collection::<Document>("bridge_definitions")
        .delete_one(doc! {"_id":"legacy","owner":"a"})
        .await
        .unwrap();
    let mut completed = false;
    for _ in 0..300 {
        let batch = erase_records(&db, &targets, &mut cursor, NOW)
            .await
            .unwrap();
        assert!(batch.deleted.is_empty() && batch.redacted.is_empty());
        if !batch.has_more {
            completed = true;
            break;
        }
    }
    assert!(
        completed,
        "removing unsupported personal residue permits continuation"
    );
    assert_eq!(count(&db, "bridge_definitions").await, 1);
    assert_eq!(
        db.collection::<Document>("bridge_definitions")
            .find_one(doc! {"_id":"legacy_other"})
            .await
            .unwrap(),
        Some(foreign)
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn revoke_debt_is_copied_before_sandbox_document_is_deleted() {
    let db = database().await;
    sandbox(&db, "a", "sbx_a").await;
    db.collection::<Document>("sandboxes").update_one(doc! {"_id":"sbx_a"}, doc! {"$set":{"record.credential.revoke_debt":[{"provider_key_id":"debt-id", "queued_at":NOW}]}}).await.unwrap();
    let mut inventory = ErasureInventory::default();
    let mut discovered = false;
    for _ in 0..300 {
        let batch = once(&db, &SubjectId::new("a"), &inventory, NOW)
            .await
            .unwrap();
        if batch
            .pending_key_ids
            .get("a")
            .is_some_and(|keys| keys.contains(&"debt-id".to_string()))
        {
            assert_eq!(count(&db, "sandboxes").await, 1);
            discovered = true;
            inventory.pending_key_ids.extend(
                batch
                    .pending_key_ids
                    .get("a")
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            break;
        }
        assert!(batch.has_more);
    }
    assert!(discovered);
    drain(&db, "a", &mut inventory).await;
    assert_eq!(count(&db, "sandboxes").await, 0);
    db.drop().await.unwrap();
}

#[path = "execution_tests.rs"]
mod execution;
