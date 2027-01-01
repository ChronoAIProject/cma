use std::collections::BTreeMap;

use cma_core_store::retirement_archive::{
    export::{
        check_object, document_objects, require_historical_request, HistoricalReceipts,
        ReceiptSource, Totals,
    },
    export_rules::*,
    ExternalRecord, Manifest, Request, REFUSED,
};
use layer3_adapter::permanent_custody::{digest, CustodyPolicy, ObjectReceipt, PermanentCustody};
use mongodb::bson::doc;

use super::retirement_archive_census::{manifest, row};

struct Stored(BTreeMap<String, Vec<u8>>);

#[async_trait::async_trait]
impl PermanentCustody for Stored {
    async fn policy(&self) -> Result<CustodyPolicy, &'static str> {
        Err(REFUSED)
    }

    async fn retain(&self, _: &str, _: Vec<u8>) -> Result<ObjectReceipt, &'static str> {
        panic!("a historical census must not create an object")
    }

    async fn read(&self, receipt: &ObjectReceipt) -> Result<Vec<u8>, &'static str> {
        self.0.get(&receipt.key).cloned().ok_or(REFUSED)
    }
}

fn receipt(key: &str, bytes: &[u8]) -> ObjectReceipt {
    ObjectReceipt {
        key: key.into(),
        generation: "1".into(),
        sha256: digest(bytes),
        bytes: bytes.len() as u64,
    }
}

fn stored(objects: &[(&str, &[u8])]) -> Stored {
    Stored(
        objects
            .iter()
            .map(|(key, bytes)| (key.to_string(), bytes.to_vec()))
            .collect(),
    )
}

fn archive() -> Manifest {
    let mut manifest = manifest(&["agents", "sandboxes"]);
    manifest.database[0].objects = vec![receipt("one", b"one"), receipt("two", b"two")];
    manifest.external_objects = vec![ExternalRecord {
        key: "source".into(),
        sha256: digest(b"text"),
        object: receipt("text", b"text"),
    }];
    manifest
}

#[tokio::test]
async fn a_historical_census_returns_only_the_equal_stored_objects() {
    let archive = archive();
    let receipts = HistoricalReceipts::new(&archive);
    let custody = stored(&[("one", b"one"), ("two", b"two"), ("text", b"text")]);
    let mut agents = row("agents");
    assert_eq!(
        receipts.chunk(&custody, &agents, b"one".to_vec()).await,
        Ok(Some(receipt("one", b"one")))
    );
    assert_eq!(
        receipts.chunk(&custody, &agents, b"two".to_vec()).await,
        Err(REFUSED)
    );
    agents.objects.push(receipt("one", b"one"));
    assert_eq!(
        receipts.chunk(&custody, &agents, b"two".to_vec()).await,
        Ok(Some(receipt("two", b"two")))
    );
    agents.objects.push(receipt("two", b"two"));
    assert_eq!(
        receipts.chunk(&custody, &agents, b"three".to_vec()).await,
        Err(REFUSED)
    );
    assert_eq!(
        receipts
            .chunk(&custody, &row("newer"), b"new".to_vec())
            .await,
        Ok(None)
    );
    assert_eq!(
        receipts
            .external_object(&custody, "source", b"text".to_vec())
            .await,
        Ok(receipt("text", b"text"))
    );
    for (key, data) in [("source", &b"other"[..]), ("unknown", &b"text"[..])] {
        assert_eq!(
            receipts.external_object(&custody, key, data.to_vec()).await,
            Err(REFUSED)
        );
    }
}

#[tokio::test]
async fn a_stored_object_has_the_same_length_and_content() {
    assert!(archive_object_matches(3, 3, true));
    assert!(!archive_object_matches(3, 4, true));
    assert!(!archive_object_matches(3, 3, false));

    let custody = stored(&[("one", b"one"), ("changed", b"six")]);
    let own = receipt("one", b"one");
    assert_eq!(check_object(&custody, &own, b"one").await, Ok(()));
    let mut longer = own.clone();
    longer.bytes = 4;
    let mut other = own.clone();
    other.sha256 = digest(b"two");
    for refused in [
        longer,
        other,
        receipt("changed", b"one"),
        receipt("missing", b"one"),
    ] {
        assert_eq!(
            check_object(&custody, &refused, b"one").await,
            Err(REFUSED),
            "{refused:?}"
        );
    }
}

#[test]
fn a_digest_is_compared_as_text() {
    assert!(archive_digest_matches(&digest(b"one"), &digest(b"one")));
    assert!(!archive_digest_matches(&digest(b"one"), &digest(b"two")));
    assert!(!archive_digest_matches("ab", "AB"));
}

#[test]
fn an_archive_belongs_to_one_request() {
    assert!(archive_historical_request(true, true, true));
    assert!(!archive_historical_request(false, true, true));
    assert!(!archive_historical_request(true, false, true));
    assert!(!archive_historical_request(true, true, false));

    let archive = archive();
    let request = Request {
        format: 1,
        operation_id: archive.operation_id.clone(),
        sandbox_id: "sbx_one".into(),
        expected_revision: 1,
        source_sha256: archive.original_source.sha256.clone(),
        retirement_intent_sha256: digest(b"intent"),
        home_identity: "home".into(),
        cohort_sha256: digest(b"cohort"),
        epoch: 1,
        roots: vec![],
        exclusion_receipt: "exclusion".into(),
        exclusion_sha256: digest(b"exclusion"),
    };
    assert_eq!(
        require_historical_request(&archive, &request, b"request"),
        Ok(())
    );
    assert_eq!(
        require_historical_request(&archive, &request, b"another"),
        Err(REFUSED)
    );
    let mut foreign = request.clone();
    foreign.operation_id = "another".into();
    let mut changed = request;
    changed.source_sha256 = digest(b"another");
    for refused in [foreign, changed] {
        assert_eq!(
            require_historical_request(&archive, &refused, b"request"),
            Err(REFUSED)
        );
    }
}

#[test]
fn the_sandbox_row_is_pending_or_still_the_source() {
    for (admitted, pending, check) in [
        (false, false, ArchiveParentCheck::Source),
        (false, true, ArchiveParentCheck::Source),
        (true, true, ArchiveParentCheck::Accepted),
        (true, false, ArchiveParentCheck::Refuse),
    ] {
        assert_eq!(archive_parent_check(admitted, pending), check);
    }
}

#[test]
fn only_a_missing_optional_collection_is_empty() {
    assert!(archive_collection_absent(true, false));
    assert!(!archive_collection_absent(true, true));
    assert!(!archive_collection_absent(false, false));
}

#[test]
fn an_archive_has_a_limit_of_rows_and_bytes() {
    assert_eq!(MAX_BYTES, 32 * 1024 * 1024 * 1024);
    assert!(archive_total_allowed(MAX_DOCUMENTS, MAX_BYTES));
    assert!(!archive_total_allowed(MAX_DOCUMENTS + 1, 0));
    assert!(!archive_total_allowed(0, MAX_BYTES + 1));

    let mut totals = Totals {
        documents: MAX_DOCUMENTS - 1,
        bytes: 0,
    };
    assert_eq!(totals.add(MAX_BYTES), Ok(()));
    assert_eq!(totals.add(0), Err(REFUSED));
    let mut totals = Totals::default();
    assert_eq!(totals.add(MAX_BYTES + 1), Err(REFUSED));
}

#[test]
fn a_started_object_is_closed_before_it_is_too_large() {
    assert_eq!(CHUNK, 4 * 1024 * 1024);
    assert!(!archive_chunk_full(0, CHUNK + 1));
    assert!(!archive_chunk_full(1, CHUNK - 1));
    assert!(archive_chunk_full(1, CHUNK));
    assert!(archive_chunk_full(CHUNK + 1, 0));
    assert!(archive_chunk_full(1, usize::MAX));
}

#[tokio::test]
async fn a_deleted_document_adds_nothing_and_an_unknown_one_refuses() {
    for (deleted, version, step) in [
        (true, None, DocumentObjects::None),
        (true, Some(1), DocumentObjects::None),
        (false, Some(1), DocumentObjects::Read),
        (false, Some(2), DocumentObjects::Refuse),
        (false, None, DocumentObjects::Refuse),
    ] {
        assert_eq!(archive_document_objects(deleted, version), step);
    }

    let archive = archive();
    let receipts = HistoricalReceipts::new(&archive);
    let custody = stored(&[]);
    let unreadable = doc! {"document_schema_version": 1_i64, "record": {}};
    let newer = doc! {"document_schema_version": 2_i64, "record": {}};
    for (row, deleted, objects) in [
        (&newer, true, Ok(vec![])),
        (&newer, false, Err(REFUSED)),
        (&unreadable, false, Err(REFUSED)),
    ] {
        assert_eq!(
            document_objects(row, deleted, &custody, None, &receipts).await,
            objects
        );
    }
}
