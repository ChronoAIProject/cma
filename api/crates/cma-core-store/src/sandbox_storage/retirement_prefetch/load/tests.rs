use super::{take_doc, take_docs};
use crate::sandbox_transactions::ApplyError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, oid::ObjectId, Bson, DateTime, Document, Timestamp};

/// One value of each other kind that a batch may carry.
fn others() -> Vec<Bson> {
    vec![
        Bson::Null,
        Bson::Undefined,
        Bson::MinKey,
        Bson::MaxKey,
        Bson::Boolean(true),
        Bson::Int32(1),
        Bson::Int64(1),
        Bson::Double(1.0),
        Bson::String("row".into()),
        Bson::Symbol("row".into()),
        Bson::ObjectId(ObjectId::from_bytes([1; 12])),
        Bson::DateTime(DateTime::from_millis(1)),
        Bson::Timestamp(Timestamp {
            time: 1,
            increment: 1,
        }),
    ]
}

fn message<T>(result: Result<T, ApplyError>) -> String {
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message))) => message,
        Err(_) => panic!("another error"),
        Ok(_) => panic!("the value was taken"),
    }
}

#[test]
fn only_a_document_is_taken_out_of_the_batch() {
    let mut batch = doc! {"sandbox": {"_id": "sbx"}};
    assert_eq!(
        take_doc(&mut batch, "sandbox").ok(),
        Some(doc! {"_id": "sbx"})
    );
    assert!(batch.is_empty());
    let missing = "missing retirement prefetch sandbox";
    assert_eq!(message(take_doc(&mut batch, "sandbox")), missing);
    for other in others().into_iter().chain([Bson::Array(vec![])]) {
        let mut batch = doc! {"sandbox": other.clone()};
        assert_eq!(message(take_doc(&mut batch, "sandbox")), missing, "{other}");
    }
}

#[test]
fn only_a_list_of_documents_is_taken_out_of_the_batch() {
    let rows = vec![doc! {"_id": "one"}, doc! {"_id": "two"}];
    let mut batch = doc! {"rows": rows.clone(), "none": []};
    assert_eq!(take_docs(&mut batch, "rows").ok(), Some(rows));
    assert_eq!(take_docs(&mut batch, "none").ok(), Some(vec![]));
    assert!(batch.is_empty());
    let missing = "missing retirement prefetch rows";
    assert_eq!(message(take_docs(&mut batch, "rows")), missing);
    for other in others()
        .into_iter()
        .chain([Bson::Document(Document::new())])
    {
        let mut batch = doc! {"rows": other.clone()};
        assert_eq!(message(take_docs(&mut batch, "rows")), missing, "{other}");
    }
    for other in others().into_iter().chain([Bson::Array(vec![])]) {
        let mut batch = doc! {"rows": [{"_id": "one"}, other.clone()]};
        let invalid = "invalid retirement prefetch rows";
        assert_eq!(message(take_docs(&mut batch, "rows")), invalid, "{other}");
    }
}
