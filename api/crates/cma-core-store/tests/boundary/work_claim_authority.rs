use cma_core_store::work_claim_authority::{
    due_unleased, eligible,
    rules::{acquisition_deadline, held_work_fence, AcquisitionDeadline},
    without_ledger_maintenance,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, DateTime, Document};

#[test]
fn ordinary_claim_preserves_exact_bson_deadline_and_fence() {
    assert_eq!(held_work_fence("member", i64::MAX as u64), Some(i64::MAX));
    assert_eq!(held_work_fence("member", i64::MAX as u64 + 1), None);
    assert_eq!(held_work_fence("member", 0), None);
    assert_eq!(held_work_fence("", 1), None);
    assert_eq!(held_work_fence(" ", 1), Some(1));
    assert_eq!(acquisition_deadline(None), AcquisitionDeadline::Due);
    assert_eq!(
        acquisition_deadline(Some(20_000)),
        AcquisitionDeadline::Future(20_000)
    );

    let conditions = |filter: &Document| {
        filter
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap()
            .clone()
    };
    assert_eq!(conditions(&due_unleased()).len(), 2);
    let eligible_filter = eligible("1970-01-01T00:00:20Z").unwrap();
    let mut expected = conditions(&due_unleased());
    expected.push(Bson::Document(
        doc! {"$gt": [DateTime::from_millis(20_000), "$$NOW"]},
    ));
    assert_eq!(conditions(&eligible_filter), expected);
    assert_eq!(eligible("no date"), Err(SandboxStoreError::Conflict));
    assert_eq!(
        without_ledger_maintenance(doc! {"_id": "sbx_claim", "ledger_maintenance": Bson::Null}),
        doc! {"_id": "sbx_claim", "ledger_maintenance": {"$exists": false}}
    );
}
