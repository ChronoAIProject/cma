use cma_am_reporting::ProjectionBatch;
use mongodb::bson::{doc, Document};

#[test]
fn bson_projection_budget_counts_encoded_bytes_and_refuses_without_mutation() {
    let document = doc! {
        "report_id": "r", "generation": 1_i64, "kind": "line",
        "metric": 0_i64, "series": "s", "chunk": 0_i64,
    };
    let mut batch = ProjectionBatch::new(178);
    batch.push(document.clone()).unwrap();
    assert_eq!(batch.remaining_bytes(), 0);
    assert_eq!(
        batch.push(document.clone()).unwrap_err().to_string(),
        "reporting budget exhausted; retry with a narrower range"
    );
    let stored = batch.into_documents();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].as_bytes().len(), 178);
    let mut decoded = Document::try_from(stored.into_iter().next().unwrap()).unwrap();
    assert!(decoded
        .remove("_id")
        .unwrap()
        .as_str()
        .unwrap()
        .starts_with("p:"));
    assert_eq!(decoded, document);
}
