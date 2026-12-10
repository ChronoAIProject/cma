use super::*;
use crate::retirement_archive::{ExclusionReceipt, Result, Verification};
use layer3_adapter::permanent_custody::{CustodyPolicy, ObjectReceipt};
use std::sync::atomic::{AtomicUsize, Ordering};

struct DelayedPolicy<'a> {
    inner: &'a Custody,
    expires: u64,
    calls: AtomicUsize,
}
#[async_trait::async_trait]
impl PermanentCustody for DelayedPolicy<'_> {
    async fn policy(&self) -> Result<CustodyPolicy> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 1 {
            while layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339()).unwrap()
                <= self.expires
            {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        self.inner.policy().await
    }
    async fn retain(&self, operation: &str, data: Vec<u8>) -> Result<ObjectReceipt> {
        self.inner.retain(operation, data).await
    }
    async fn read(&self, receipt: &ObjectReceipt) -> Result<Vec<u8>> {
        self.inner.read(receipt).await
    }
}
async fn prepare(
    temp: &Temp,
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &Custody,
) -> (
    RetirementArchiveReceipt,
    crate::retirement_archive::Manifest,
) {
    store.admit(request, bytes).await.unwrap();
    let manifest_receipt = export::publish(store, request, bytes, custody, None)
        .await
        .unwrap();
    let manifest = verify::load(custody, &manifest_receipt, request, bytes)
        .await
        .unwrap();
    let verification: Verification = verify::restore(
        custody,
        &manifest_receipt,
        request,
        bytes,
        &temp.0.join("restore"),
    )
    .await
    .unwrap();
    let verification_bytes = serde_json::to_vec(&verification).unwrap();
    let restored = custody
        .retain(&request.operation_id, verification_bytes.clone())
        .await
        .unwrap();
    store
        .retain_restore(request, bytes, &restored)
        .await
        .unwrap();
    store
        .retain_verification_evidence(request, bytes, &verification_bytes)
        .await
        .unwrap();
    (
        RetirementArchiveReceipt {
            manifest_sha256: manifest_receipt.sha256,
            custody_sha256: verification.custody_sha256,
            verification_sha256: restored.sha256,
        },
        manifest,
    )
}
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn exclusion_expiring_during_final_census_cannot_release_the_hold() {
    let (temp, store, mut request, _) = fixture().await;
    let mut exclusion: ExclusionReceipt =
        serde_json::from_slice(&std::fs::read(&request.exclusion_receipt).unwrap()).unwrap();
    let expiry = layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339()).unwrap() + 30;
    exclusion.expires_at =
        layer2_core::rfc3339_at(std::time::UNIX_EPOCH + std::time::Duration::from_secs(expiry));
    let exclusion_bytes = serde_json::to_vec(&exclusion).unwrap();
    temp.write("exclusion.json", &exclusion_bytes);
    request.exclusion_sha256 = digest(&exclusion_bytes);
    let bytes = serde_json::to_vec(&request).unwrap();
    let custody = Custody::default();
    let (receipt, manifest) = prepare(&temp, &store, &request, &bytes, &custody).await;
    let slow = DelayedPolicy {
        inner: &custody,
        expires: expiry,
        calls: 0.into(),
    };
    assert_eq!(
        export::build(&store, &request, &bytes, &slow, None)
            .await
            .unwrap(),
        manifest
    );
    assert!(export::exclusion(&request).is_err());
    let held = store.inspect(&request.sandbox_id).await.unwrap();
    assert!(store.complete(&request, &bytes, receipt).await.is_err());
    assert_eq!(store.inspect(&request.sandbox_id).await.unwrap(), held);
    assert!(read_sandbox(&held).unwrap().retirement_archive_pending());
    store.database.drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn changed_or_unreadable_final_authority_preserves_hold_and_committed_replay() {
    let (temp, store, request, bytes) = fixture().await;
    let custody = Custody::default();
    let (receipt, _) = prepare(&temp, &store, &request, &bytes, &custody).await;
    let held = store.inspect(&request.sandbox_id).await.unwrap();
    let authority = std::fs::read(&request.exclusion_receipt).unwrap();
    let wrong_custody = RetirementArchiveReceipt {
        custody_sha256: "f".repeat(64),
        ..receipt.clone()
    };
    assert!(store
        .complete(&request, &bytes, wrong_custody)
        .await
        .is_err());
    assert_eq!(store.inspect(&request.sandbox_id).await.unwrap(), held);
    temp.write("exclusion.json", b"changed authority");
    assert!(store
        .complete(&request, &bytes, receipt.clone())
        .await
        .is_err());
    std::fs::remove_file(&request.exclusion_receipt).unwrap();
    assert!(store
        .complete(&request, &bytes, receipt.clone())
        .await
        .is_err());
    assert_eq!(store.inspect(&request.sandbox_id).await.unwrap(), held);
    temp.write("exclusion.json", &authority);
    let (archive, observed) = commit_support::begin(&store).await;
    let result = archive.complete(&request, &bytes, receipt.clone()).await;
    commit_support::finish(&store, observed).await;
    result.unwrap();
    let committed = store.inspect(&request.sandbox_id).await.unwrap();
    assert!(!read_sandbox(&committed)
        .unwrap()
        .retirement_archive_pending());
    assert_eq!(
        crate::store::retirement_archive::archive_pending(&committed),
        Ok(false)
    );
    let mut malformed = committed.clone();
    malformed
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("lifecycle")
        .unwrap()
        .get_document_mut("retirement_archive")
        .unwrap()
        .insert("verified", doc! {});
    assert!(crate::store::retirement_archive::archive_pending(&malformed).is_err());
    let mut foreign = committed.clone();
    foreign
        .get_document_mut("op_lease")
        .unwrap()
        .insert("op_id", "different-retirement");
    assert!(crate::store::retirement_archive::archive_pending(&foreign).is_err());
    let mut missing_hold = committed.clone();
    missing_hold
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("lifecycle")
        .unwrap()
        .remove("retirement_archive");
    assert!(crate::store::retirement_archive::archive_pending(&missing_hold).is_err());
    for field in [ORIGINAL, MANIFEST, RESTORE, RESTORE_EVIDENCE] {
        missing_hold.remove(field);
    }
    assert!(missing_hold.contains_key(ADMITTED));
    assert!(crate::store::retirement_archive::archive_pending(&missing_hold).is_err());
    let field = "retirement_archive_restore_evidence_v1";
    let verified_bytes = committed.get_binary_generic(field).unwrap();
    store
        .parents()
        .update_one(
            doc! { "_id": &request.sandbox_id },
            doc! { "$unset": { field: "" } },
        )
        .await
        .unwrap();
    let historical = store.inspect(&request.sandbox_id).await.unwrap();
    assert!(crate::store::retirement_archive::archive_pending(&historical).is_err());
    let wrong_bytes = b"changed verification";
    assert!(store
        .retain_verification_evidence(&request, &bytes, wrong_bytes)
        .await
        .is_err());
    store
        .retain_verification_evidence(&request, &bytes, verified_bytes)
        .await
        .unwrap();
    assert_eq!(store.inspect(&request.sandbox_id).await.unwrap(), committed);
    // Reconciliation acknowledges the existing release, even with no local
    // authority file. It must not reacquire a lease or write a second usage event.
    std::fs::remove_file(&request.exclusion_receipt).unwrap();
    store
        .complete(&request, &bytes, receipt.clone())
        .await
        .unwrap();
    let mut wrong = receipt;
    wrong.custody_sha256 = "0".repeat(64);
    assert!(store.complete(&request, &bytes, wrong).await.is_err());
    assert_eq!(store.inspect(&request.sandbox_id).await.unwrap(), committed);
    verify_pre_native_source_import(&store, request, &committed, verified_bytes).await;
    store.database.drop().await.unwrap();
}

async fn verify_pre_native_source_import(
    store: &ArchiveStore,
    mut request: Request,
    committed: &Document,
    verified_bytes: &[u8],
) {
    let mut evidence = committed.get_document(ORIGINAL).unwrap().clone();
    let mut source: Document =
        mongodb::bson::deserialize_from_slice(evidence.get_binary_generic("source").unwrap())
            .unwrap();
    source.remove("op_lease");
    source.remove("owner_slot_released");
    let source_bytes = mongodb::bson::serialize_to_vec(&source).unwrap();
    request.source_sha256 = digest(&source_bytes);
    let bytes = serde_json::to_vec(&request).unwrap();
    evidence.insert("source", binary(&source_bytes));
    evidence.insert("request", binary(&bytes));
    let filter = doc! { "_id": &request.sandbox_id };
    store
        .parents()
        .update_one(
            filter.clone(),
            doc! {
                "$set": {
                    ORIGINAL: &evidence,
                    "record.lifecycle.retirement_archive.source_sha256": &request.source_sha256,
                    "record.lifecycle.retirement_archive.plan_sha256": digest(&bytes),
                },
                "$unset": { "op_lease": "", RESTORE_EVIDENCE: "" },
            },
        )
        .await
        .unwrap();
    let historical = store.inspect(&request.sandbox_id).await.unwrap();
    assert!(crate::store::retirement_archive::archive_pending(&historical).is_err());
    store
        .retain_verification_evidence(&request, &bytes, verified_bytes)
        .await
        .unwrap();
    let imported = store.inspect(&request.sandbox_id).await.unwrap();
    assert_eq!(
        crate::store::retirement_archive::archive_pending(&imported),
        Ok(false)
    );
    store
        .retain_verification_evidence(&request, &bytes, verified_bytes)
        .await
        .unwrap();
    assert_eq!(store.inspect(&request.sandbox_id).await.unwrap(), imported);

    evidence.insert("intent", binary(b"changed historical intent"));
    store
        .parents()
        .update_one(filter, doc! { "$set": { ORIGINAL: evidence } })
        .await
        .unwrap();
    assert!(store
        .retain_verification_evidence(&request, &bytes, verified_bytes)
        .await
        .is_err());
}
