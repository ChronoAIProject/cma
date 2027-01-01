#![cfg(feature = "reporting")]

use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    raw_allocation_event::{read, RawAllocationError},
    sandbox_usage::{Allocation, UsageEvent, UsageEventKind},
};
use mongodb::bson::{self, doc, raw::CString, Document, RawBsonRef, RawDocument, RawDocumentBuf};

fn fixture(revision: u64) -> (UsageEvent, Document) {
    let allocation = Allocation {
        running: true,
        cpu_millis: 1200,
        memory_mib: 32,
        disk_gib: 4,
    };
    let event = UsageEvent {
        sandbox_id: SandboxId("sbx-fixture".into()),
        owner: SubjectId("owner-fixture".into()),
        revision,
        source_seq: 1,
        kind: UsageEventKind::Checkpoint,
        started_at: 100,
        ended_at: 400,
        quantity: allocation.usage(300).unwrap(),
        next_allocation: allocation.clone(),
        allocation,
        status: "active".into(),
    };
    let row = doc! {
        "_id": event.transaction_id(), "owner": event.owner.as_str(),
        "sandbox_id": event.sandbox_id.as_str(), "revision": revision as i64,
        "started_at": 100_i64, "ended_at": 400_i64,
        "document_schema_version": 1_i64, "record": bson::serialize_to_bson(&event).unwrap(),
    };
    (event, row)
}

fn decode(row: &Document, version: i64) -> Result<UsageEvent, RawAllocationError> {
    read(&RawDocumentBuf::try_from(row).unwrap(), version)
}

#[test]
fn raw_event_preserves_the_schema_types_and_large_integer_coordinates() {
    for revision in [0, (1_u64 << 53) + 1, i64::MAX as u64] {
        let (event, mut row) = fixture(revision);
        row.insert("metadata", doc! { "nested": [1, 2, 3] });
        assert_eq!(decode(&row, 1), Ok(event.clone()));
        row.insert("document_schema_version", 1_i32);
        assert_eq!(decode(&row, 1), Ok(event));
        assert_eq!(decode(&row, 2), Err(RawAllocationError));
        row.insert("document_schema_version", 1.0_f64);
        assert_eq!(decode(&row, 1), Err(RawAllocationError));
    }
}

#[test]
fn raw_event_refuses_duplicate_authority_and_wrongly_typed_coordinates() {
    let (_, row) = fixture(1);
    let encoded = RawDocumentBuf::try_from(&row).unwrap();
    for key in [
        "document_schema_version",
        "record",
        "_id",
        "owner",
        "sandbox_id",
        "revision",
        "started_at",
        "ended_at",
    ] {
        let mut duplicate = encoded.clone();
        duplicate.append(
            CString::try_from(key).unwrap(),
            encoded.get(key).unwrap().unwrap(),
        );
        assert_eq!(read(&duplicate, 1), Err(RawAllocationError), "{key}");
    }
    for (key, value) in [("revision", 1_i32), ("started_at", 100), ("ended_at", 400)] {
        let mut drifted = row.clone();
        drifted.insert(key, value);
        assert_eq!(decode(&drifted, 1), Err(RawAllocationError), "{key}");
    }
}

#[test]
fn raw_event_validates_unrecognized_nested_bson_and_the_event_identity() {
    let (_, row) = fixture(1);
    let mut different_owner = row.clone();
    different_owner.insert("owner", "other-owner");
    assert_eq!(decode(&different_owner, 1), Err(RawAllocationError));

    // The raw document header is intact. Its string element lacks a length and contents.
    let malformed = RawDocument::from_bytes(&[8, 0, 0, 0, 2, b'x', 0, 0]).unwrap();
    let mut encoded = RawDocumentBuf::try_from(&row).unwrap();
    encoded.append(
        CString::try_from("unrecognized_metadata").unwrap(),
        RawBsonRef::Document(malformed),
    );
    assert_eq!(read(&encoded, 1), Err(RawAllocationError));
}
