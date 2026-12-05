use super::*;
use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::sandbox_transactions::atomic_update::ActiveImageUpdate;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStore;
use mongodb::bson::doc;

async fn active_detached_home() -> (MongoSandboxStore, mongodb::Database, Sandbox, Document) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_detached_home_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let home = sandbox.lifecycle.home.as_deref_mut().unwrap();
    home.native_pool = None;
    let attachment = home.attachment().unwrap();
    let receipt = &attachment.receipt;
    let origin = receipt.native_authority.as_deref().unwrap();
    let claim = &origin.claim;
    let authority = bson::serialize_to_document(&DetachedHomeAuthority {
        claim_name: claim.name.clone(),
        claim_uid: claim.uid.clone(),
        sandbox_name: claim.sandbox_name.clone().unwrap(),
        sandbox_uid: origin.sandbox_uid.clone(),
        pvc_name: receipt.storage_reference.clone(),
        pvc_uid: origin.pvc_uid.clone(),
        pool_id: claim.request.pool.config_sha256.clone(),
        image: claim.request.pool.spec.image.uri.clone(),
        home_attachment: attachment.clone(),
        home_receipt: receipt.clone(),
    })
    .unwrap();
    let mut row = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
    row.insert("owner_epoch", 1_i64);
    row.insert(DETACHED_AUTHORITY, authority);
    store.sandboxes.insert_one(row.clone()).await.unwrap();
    (store, client.database(&name), sandbox, row)
}

fn assert_claim(target: &QuiescenceTarget, sandbox: &Sandbox) {
    let home = sandbox.lifecycle.home.as_deref().unwrap();
    assert!(home.native_pool.is_none());
    let receipt = home.receipt.as_ref().unwrap();
    let original = &receipt.native_authority.as_ref().unwrap().claim;
    let QuiescenceTarget::Allocation {
        allocation_id,
        claim: Some(claim),
        controller: None,
    } = target
    else {
        panic!("admission did not retain the exact detached claim");
    };
    assert_eq!(allocation_id, sandbox.id.as_str());
    assert_eq!(claim.uid, original.uid);
    assert_eq!(claim.resource_version, original.resource_version);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn wpv2_detached_home_pause_admits_exact_claim() {
    let (store, database, sandbox, row) = active_detached_home().await;
    let mut wrong = row.get_document(DETACHED_AUTHORITY).unwrap().clone();
    wrong.insert("pvc_uid", "different-volume");
    let filter = doc! {"_id": sandbox.id.as_str()};
    store
        .sandboxes
        .update_one(filter.clone(), doc! {"$set": {DETACHED_AUTHORITY: wrong}})
        .await
        .unwrap();
    assert!(matches!(
        store.get_sandbox(&sandbox.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store.sandboxes.replace_one(filter, row).await.unwrap();
    let ctx = store.admit_updated_sandbox_pause_fixture(&sandbox).await;
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    assert_eq!(
        ctx.quiescence_target,
        QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().unwrap(),
            home_identity,
        }
    );
    let persisted = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(persisted.status, SandboxStatus::Pausing);
    assert_eq!(persisted.lifecycle.home, sandbox.lifecycle.home);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn wpv2_detached_home_update_preserves_home_and_admits_exact_claim() {
    let (store, database, sandbox, _) = active_detached_home().await;
    let read = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert!(read.supports_retained_runtime_update());
    let at_ms = store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let (rotating, _, _) = store
        .stage_active_image_update(
            &mut session,
            &read,
            ActiveImageUpdate {
                request_id: "fixture-wpv2-update-request",
                operation_id: "fixture-wpv2-update",
                target_image: &image,
                owner_member: "fixture-member",
                owner_epoch: 1,
                admitted_at_ms: at_ms,
                at: &at,
            },
            None,
        )
        .await
        .unwrap_or_else(|_| panic!("detached Home Update admission failed"));
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.lifecycle.home, sandbox.lifecycle.home);
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_claim(&ctx.quiescence_target, &sandbox);
    database.drop().await.unwrap();
}
