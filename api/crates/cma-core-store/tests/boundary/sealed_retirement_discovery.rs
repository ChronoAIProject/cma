use cma_core_store::sealed_retirement_discovery::{
    due_retirement_filter, retirement_projection,
    rules::{
        retirement_page_checkpoint, retirement_page_key, retirement_page_mode, RetirementPageKey,
        RetirementPageMode,
    },
};
use mongodb::bson::doc;

#[test]
fn due_query_and_projection_keep_the_original_documents() {
    assert_eq!(
        due_retirement_filter(),
        doc! {
            "status": "retiring",
            "$or": [
                { "retirement_seal.receipt": { "$type": "object" } },
                {
                    "retirement_seal": { "$exists": false },
                    "operator_retirement_admission.op_id": { "$type": "string" },
                    "operator_retirement_admission.op_fence": { "$type": ["int", "long"] },
                    "$expr": { "$and": [
                        { "$eq": ["$operator_retirement_admission.op_id", "$op_lease.op_id"] },
                        { "$eq": ["$operator_retirement_admission.op_fence", "$op_lease.op_fence"] },
                    ] },
                },
            ],
        }
    );
    assert_eq!(
        retirement_projection(),
        doc! { "_id": 1, "owner": 1, "shard_id": 1, "op_lease": 1,
            "needs_operator_seal": { "$eq": [{ "$type": "$retirement_seal" }, "missing"] },
        }
    );
}

#[test]
fn retirement_scan_uses_the_original_scope_and_boundary() {
    assert_eq!(
        retirement_page_mode(0, 200, true, true),
        RetirementPageMode::Invalid
    );
    assert_eq!(
        retirement_page_mode(200, 200, false, true),
        RetirementPageMode::Invalid
    );
    assert_eq!(
        retirement_page_mode(201, 200, true, false),
        RetirementPageMode::Invalid
    );
    assert_eq!(
        retirement_page_mode(200, 200, true, true),
        RetirementPageMode::Empty
    );
    assert_eq!(
        retirement_page_mode(200, 200, true, false),
        RetirementPageMode::Scan
    );
    assert_eq!(retirement_page_key(None), RetirementPageKey::StringId);
    assert_eq!(
        retirement_page_key(Some("sbx_previous")),
        RetirementPageKey::After("sbx_previous")
    );
    assert!(!retirement_page_checkpoint(49, 50));
    assert!(retirement_page_checkpoint(50, 50));
    assert!(!retirement_page_checkpoint(51, 50));
}
