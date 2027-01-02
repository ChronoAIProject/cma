use cma_core_store::create_rollback::stored_document_custody::stored_document_matches;
use mongodb::bson::doc;

#[test]
fn stored_document_match_preserves_raw_equality_and_absence() {
    let expected = doc! {"op_id": "original", "op_fence": 2_i64};
    let exact = expected.clone();
    let foreign = doc! {"op_id": "different", "op_fence": 2_i64};
    let equal = |left: &mongodb::bson::Document, right: &mongodb::bson::Document| left == right;
    assert!(stored_document_matches(&expected, Some(&exact), equal));
    assert!(!stored_document_matches(&expected, Some(&foreign), equal));
    assert!(!stored_document_matches(&expected, None, |_, _| panic!("absent custody cannot compare")));
}
