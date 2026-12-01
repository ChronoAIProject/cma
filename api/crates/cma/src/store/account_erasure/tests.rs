use super::*;
use mongodb::{
    bson::{doc, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};
use std::sync::{Arc, Mutex};

async fn once(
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
    sandbox.work = layer2_core::sandbox::SandboxWorkState::new(
        layer2_core::sandbox::SandboxWorkStep::None,
        NOW.into(),
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_erasure_refuses_partial_native_retirement_on_historical_path() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let db = database().await;
    let owner = SubjectId::new("acct:historical");
    let id = "sbx_historical";
    sandbox(&db, owner.as_str(), id).await;
    let parents = db.collection::<Document>("sandboxes");
    let filter = doc! {"_id": id};
    let foreign = ActiveOpLease::successor(
        None,
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    for (field, value) in [
        (
            "op_lease",
            mongodb::bson::serialize_to_bson(&foreign).unwrap(),
        ),
        (
            "retirement_no_effect_proofs",
            mongodb::bson::Bson::Array(Vec::new()),
        ),
        (
            "retirement_preemption",
            mongodb::bson::Bson::Document(Document::new()),
        ),
    ] {
        parents
            .update_one(filter.clone(), doc! {"$set": {field: value}})
            .await
            .unwrap();
        assert!(
            once(&db, &owner, &ErasureInventory::default(), NOW)
                .await
                .is_err(),
            "accepted {field} in preflight"
        );
        assert!(
            super::sandbox_claims::erase_sandbox_page(&db, filter.clone())
                .await
                .is_err(),
            "deleted a parent with {field}"
        );
        assert!(parents.find_one(filter.clone()).await.unwrap().is_some());
        parents
            .update_one(filter.clone(), doc! {"$unset": {field: ""}})
            .await
            .unwrap();
    }
    let batch = once(&db, &owner, &ErasureInventory::default(), NOW)
        .await
        .unwrap();
    assert!(!batch.waiting);
    assert_eq!(
        super::sandbox_claims::erase_sandbox_page(&db, filter)
            .await
            .unwrap(),
        1
    );
    db.drop().await.unwrap();
}

pub(super) fn retain_workspace_fixture_runtime(sandbox: &mut layer2_core::sandbox::Sandbox) {
    sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    sandbox.lifecycle.home = Some(Box::new(
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
            &sandbox.id,
        ),
    ));
}

pub(super) async fn publish_fixture_workspace_ready(
    store: &crate::store::MongoSandboxStore,
    parent: &layer2_core::sandbox::Sandbox,
    id: &layer2_core::WorkspaceId,
) -> layer2_core::sandbox::Workspace {
    use layer2_core::sandbox::store::{
        ClaimedWork, WorkAuthority, WorkspaceStore, WorkspaceWorkerStore, WORK_LEASE_SECONDS,
    };
    use std::time::{Duration, SystemTime};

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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_outbox_erasure_preserves_a_parent_with_missing_expected_settlement() {
    use crate::store::account_deletions::MongoAccountDeletionStore;
    use crate::store::outbox_debts::{
        DebtRef, DebtResource, ExpectedDebtGroup, ExpectedDebtGroups, Origin,
        RetirementNoEffectProof,
    };
    use layer2_core::{
        account_deletion::AccountDeletionStore,
        sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        CompensationDebtKind, SandboxId,
    };

    let db = database().await;
    let subject = SubjectId::new("acct:missing-evidence");
    let id = SandboxId::new("sbx_missing_evidence");
    sandbox(&db, subject.as_str(), id.as_str()).await;
    let mut lease = ActiveOpLease::successor(
        None,
        "retire-test".into(),
        MajorOpKind::RetireSandbox,
        "member-test".into(),
        0,
    )
    .unwrap();
    lease.phase = OpExecPhase::Executing;
    let origin = Origin {
        resource: DebtResource::Sandbox(id.clone()),
        sandbox_id: id.clone(),
        owner_id: subject.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        write_fence: lease.op_fence,
    };
    let missing = |kind| ExpectedDebtGroup::Debts {
        debts: vec![DebtRef {
            key: origin.debt_key(kind),
            kind,
            origin_fence: origin.op_fence,
        }],
    };
    let groups = ExpectedDebtGroups {
        credential: missing(CompensationDebtKind::CredentialRevoke),
        channel: missing(CompensationDebtKind::ChannelUnbind),
        home: missing(CompensationDebtKind::HomeStorageRelease),
    };
    let fence = i64::try_from(origin.op_fence).unwrap();
    db.collection::<Document>("sandboxes").update_one(doc! {"_id": id.as_str()}, doc! {"$set": {
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
        "retirement_expected_debt_groups": mongodb::bson::serialize_to_document(&groups).unwrap(),
        "retirement_seal": {"receipt": {"sandbox_id": id.as_str(), "owner": subject.as_str(),
            "op_id": &origin.op_id, "op_fence": fence, "accepted_at_ms": 0_i64}},
        "owner_slot_released": true,
        "owner_slot_release_origin": {"op_id": &origin.op_id, "op_fence": fence},
        "shard_id": i32::from(origin.shard_id()),
    }}).await.unwrap();
    let batch = super::erase_records(
        &db,
        &[Target {
            subject: &subject,
            inventory: &ErasureInventory::default(),
        }],
        &mut Cursor::default(),
        NOW,
    )
    .await
    .unwrap();
    assert!(batch.has_more && batch.waiting);
    assert!(batch.deleted.is_empty());
    assert_eq!(count(&db, "sandboxes").await, 1);

    let kinds = [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::ChannelUnbind,
        CompensationDebtKind::HomeStorageRelease,
    ];
    let proofs = kinds.map(|kind| RetirementNoEffectProof {
        kind,
        evidence_id: origin
            .key_tree()
            .compensation_effect_key(kind, "no_effect", subject.as_str())
            .to_string(),
        owner_id: subject.clone(),
        sandbox_id: id.clone(),
        op_id: origin.op_id.clone(),
        origin_fence: origin.op_fence,
    });
    let [credential, channel, home] = proofs.each_ref().map(|proof| ExpectedDebtGroup::NoEffect {
        evidence_id: proof.evidence_id.clone(),
    });
    let groups = ExpectedDebtGroups {
        credential,
        channel,
        home,
    };
    let parents = db.collection::<Document>("sandboxes");
    parents.update_one(doc! {"_id": id.as_str()}, doc! {"$set": {
        "retirement_expected_debt_groups": mongodb::bson::serialize_to_document(&groups).unwrap(),
        "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&proofs).unwrap(),
    }}).await.unwrap();
    let deletions = MongoAccountDeletionStore::open(&db).await.unwrap();
    deletions
        .request(&subject, "fixture-account-erasure", NOW)
        .await
        .unwrap();
    once(&db, &subject, &ErasureInventory::default(), NOW)
        .await
        .unwrap();
    let row = parents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("quota_release_acknowledgement").unwrap(),
        &doc! {"op_id": &origin.op_id, "origin_fence": fence}
    );
    let counts = drain(&db, subject.as_str(), &mut ErasureInventory::default()).await;
    assert_eq!(counts.get("sandboxes"), Some(&1));
    assert_eq!(count(&db, "account_deletions").await, 1);
    db.drop().await.unwrap();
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
