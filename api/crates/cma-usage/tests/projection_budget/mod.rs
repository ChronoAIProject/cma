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

#[test]
fn bson_projection_identity_preserves_exact_legacy_identities() {
    for (kind, expected) in [
        (
            "contributor",
            "z:8dcf6429672b3b347ace3c1b204d9bc7268ea81dece7ceb2804552ba1ff870c0",
        ),
        (
            "Contributor",
            "p:732aa4b06fa67d9b2c56146125b94e285b89bec632a5f26a37aea741421021f9",
        ),
        (
            "line",
            "p:8275b84fe4915df3b375039ee8ec78091054bc71365dc935c9f9926c16cc64c7",
        ),
    ] {
        let row = doc! {
            "chunk": 3_i64, "series": "s", "payload": 4_i32, "metric": 2_i64,
            "kind": kind, "_id": "replaced", "generation": 1_i64, "report_id": "r",
        };
        let mut batch = ProjectionBatch::new(1_024);
        batch.push(row.clone()).unwrap();
        let mut decoded = Document::try_from(batch.into_documents().remove(0)).unwrap();
        assert_eq!(decoded.get_str("_id").unwrap(), expected);
        decoded.insert("_id", "replaced");
        assert_eq!(decoded, row);
    }
}

#[test]
fn bson_projection_append_debits_every_row_and_preserves_existing_rows_on_refusal() {
    let make_row = |series: &str| {
        doc! {
            "report_id": "r", "generation": 1_i64, "kind": "line",
            "metric": 0_i64, "series": series, "chunk": 0_i64,
        }
    };
    let retained = make_row("already here");
    let first = make_row("first");
    let second = make_row("second, longer");
    let mut incoming = ProjectionBatch::new(1_000);
    incoming.push(first.clone()).unwrap();
    incoming.push(second.clone()).unwrap();
    let incoming_bytes = 1_000 - incoming.remaining_bytes();
    let mut retained_batch = ProjectionBatch::new(1_000);
    retained_batch.push(retained.clone()).unwrap();
    let retained_bytes = 1_000 - retained_batch.remaining_bytes();

    let mut short = ProjectionBatch::new(retained_bytes + incoming_bytes - 1);
    short.push(retained).unwrap();
    assert!(short.append(incoming).is_err());
    assert_eq!(short.remaining_bytes(), incoming_bytes - 1);
    assert_eq!(short.into_documents(), retained_batch.into_documents());

    let mut incoming = ProjectionBatch::new(1_000);
    incoming.push(first).unwrap();
    incoming.push(second).unwrap();
    let mut exact = ProjectionBatch::new(incoming_bytes);
    exact.append(incoming).unwrap();
    assert_eq!(exact.remaining_bytes(), 0);
    let mut series: Vec<_> = exact
        .into_documents()
        .into_iter()
        .map(|row| {
            Document::try_from(row)
                .unwrap()
                .get_str("series")
                .unwrap()
                .to_owned()
        })
        .collect();
    series.sort();
    assert_eq!(series, ["first", "second, longer"]);
}
