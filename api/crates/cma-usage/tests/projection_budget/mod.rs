use cma_usage::ProjectionBatch;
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

#[test]
fn bson_projection_append_is_atomic_at_the_byte_limit() {
    let row = doc! {
        "report_id": "r", "generation": 1_i64, "kind": "line",
        "metric": 0_i64, "series": "s", "chunk": 0_i64,
    };
    let mut other = ProjectionBatch::new(178);
    other.push(row.clone()).unwrap();
    let mut destination = ProjectionBatch::new(177);
    assert_eq!(
        destination.append(other).unwrap_err().to_string(),
        "reporting budget exhausted; retry with a narrower range"
    );
    assert_eq!(destination.remaining_bytes(), 177);
    assert!(destination.into_documents().is_empty());
    let mut other = ProjectionBatch::new(178);
    other.push(row).unwrap();
    let mut destination = ProjectionBatch::new(178);
    destination.append(other).unwrap();
    assert_eq!(destination.remaining_bytes(), 0);
    assert_eq!(destination.into_documents()[0].as_bytes().len(), 178);
}
