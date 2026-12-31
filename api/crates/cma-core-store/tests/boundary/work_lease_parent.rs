use cma_core_store::work_lease_parent::{parent_fence_documents, rules::parent_renewal_allowed};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

#[test]
fn parent_renewal_checks_owner_state_and_bson_cas() {
    assert!(parent_renewal_allowed(
        "owner", "owner", false, false, false, false
    ));
    assert!(!parent_renewal_allowed(
        "owner", "other", false, false, false, false
    ));
    for (retirement, capture, rotating, deferred) in [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        assert!(!parent_renewal_allowed(
            "owner", "owner", retirement, capture, rotating, deferred
        ));
    }
    let (filter, update) = parent_fence_documents("sbx_parent", 7).unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": "sbx_parent",
            "document_schema_version": 1_i64,
            "revision": 7_i64,
            "$or": [
                {"runtime_writer_claim_fence": {"$exists": false}},
                {"runtime_writer_claim_fence": {"$type": "long", "$lt": i64::MAX}},
            ],
        }
    );
    assert_eq!(update, doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}});
    assert_eq!(
        parent_fence_documents("sbx_parent", i64::MAX as u64 + 1),
        Err(SandboxStoreError::Conflict)
    );
}
