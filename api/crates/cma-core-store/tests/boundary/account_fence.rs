use cma_core_store::account_fence::rules::subject_fence;

#[test]
fn subject_fence_uses_one_upsert_and_preserves_the_stored_schema() {
    let plan = subject_fence("first");
    assert_eq!(
        (plan.collection, plan.subject_key, plan.subject),
        ("sandbox_admissions", "_id", "first")
    );
    assert_eq!(
        (plan.increment_operator, plan.fence_key, plan.increment),
        ("$inc", "fence", 1_i64)
    );
    assert_eq!(
        (plan.insert_operator, plan.schema_key, plan.schema),
        ("$setOnInsert", "document_schema_version", 1_i64)
    );
    assert!(plan.upsert);
    assert_eq!(subject_fence("second").subject, "second");
}
