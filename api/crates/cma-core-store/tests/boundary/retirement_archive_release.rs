use cma_core_store::{
    retirement_archive::{
        evidence::{MANIFEST, ORIGINAL, RESTORE, RESTORE_EVIDENCE},
        original::binary,
        release::{
            archive_reference, archive_source, commit_stands, evidence_filter, evidence_kept,
        },
        release_rules::{
            archive_commit_seen, archive_evidence_next, archive_release_next, archive_source_open,
            archive_successor, ArchiveEvidenceNext, ArchiveReleaseNext,
        },
        Verification, REFUSED,
    },
    rules::CommitObservation,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::{retirement_archive::RetirementArchiveReceipt, SandboxStatus};
use layer3_adapter::permanent_custody::{digest, ObjectReceipt};
use mongodb::bson::{doc, serialize_to_bson, serialize_to_vec, Bson};

use super::retirement_archive_original::{archived, Archived, READERS};

fn object(name: &str, bytes: &[u8]) -> ObjectReceipt {
    ObjectReceipt {
        key: name.into(),
        generation: format!("{name}-generation"),
        sha256: digest(bytes),
        bytes: bytes.len() as u64,
    }
}

/// An admitted archive with both kept objects, its verification bytes and their receipt.
fn verified() -> (Archived, Vec<u8>, RetirementArchiveReceipt) {
    let mut archived = archived(true);
    let manifest = object("manifest", b"manifest");
    let custody_sha256 = "c".repeat(64);
    let verification = serde_json::to_vec(&Verification {
        format: 1,
        operation_id: archived.request.operation_id.clone(),
        manifest: manifest.clone(),
        custody_sha256: custody_sha256.clone(),
        objects: 1,
        files: 2,
        documents: 3,
        bytes: 4,
        restore_sha256: "d".repeat(64),
    })
    .unwrap();
    let restore = object("restore", &verification);
    let receipt = RetirementArchiveReceipt {
        manifest_sha256: manifest.sha256.clone(),
        custody_sha256,
        verification_sha256: restore.sha256.clone(),
    };
    let row = &mut archived.row;
    row.insert("status", "retiring");
    row.insert(MANIFEST, serialize_to_bson(&manifest).unwrap());
    row.insert(RESTORE, serialize_to_bson(&restore).unwrap());
    (archived, verification, receipt)
}

/// Keep a receipt in the gate of the row.
fn release(archived: &mut Archived, receipt: &RetirementArchiveReceipt) {
    let mut sandbox = archived.sandbox();
    let gate = sandbox.lifecycle.retirement_archive.as_mut().unwrap();
    gate.verified = Some(receipt.clone());
    let record = serialize_to_bson(&sandbox).unwrap();
    archived.row.insert("record", record);
}

#[test]
fn only_the_exact_retiring_row_is_a_source() {
    let open = |status, gated| archive_source_open(("a", "a"), (4, 4), status, gated);
    assert!(open(SandboxStatus::Retiring, false));
    assert!(!open(SandboxStatus::Retiring, true));
    assert!(!open(SandboxStatus::Retired, false));
    assert!(!open(SandboxStatus::Active, false));
    let retiring = SandboxStatus::Retiring;
    assert!(!archive_source_open(("b", "a"), (4, 4), retiring, false));
    assert!(!archive_source_open(("a", "a"), (5, 4), retiring, false));

    let Archived {
        mut request,
        bytes,
        row,
        ..
    } = archived(true);
    let original = row.get_document(ORIGINAL).unwrap();
    let source = original.get_binary_generic("source").unwrap();
    assert_eq!(
        archive_source(&row, &request, &bytes, READERS).as_ref(),
        Ok(source)
    );
    // Before its admission the row itself is the source.
    let before = mongodb::bson::deserialize_from_slice(source).unwrap();
    assert_eq!(
        archive_source(&before, &request, &bytes, READERS).as_ref(),
        Ok(source)
    );
    request.source_sha256 = "0".repeat(64);
    for row in [&row, &before] {
        assert_eq!(archive_source(row, &request, &bytes, READERS), Err(REFUSED));
    }
}

#[test]
fn a_source_is_given_only_as_bytes() {
    let mut archived = archived(true);
    let original = archived.row.get_document_mut(ORIGINAL).unwrap();
    original.insert("source", "text");
    assert_eq!(
        archive_source(&archived.row, &archived.request, &archived.bytes, READERS),
        Err(REFUSED)
    );
}

#[test]
fn an_object_is_named_only_for_its_own_request() {
    let (archived, verification, _) = verified();
    let read = |field: &str| {
        archive_reference(
            &archived.row,
            &archived.request,
            &archived.bytes,
            field,
            READERS,
        )
    };
    assert_eq!(read(RESTORE), Ok(object("restore", &verification)));
    assert_eq!(read(MANIFEST), Ok(object("manifest", b"manifest")));
    assert_eq!(read("unknown"), Err(REFUSED));
    assert_eq!(read(ORIGINAL), Err(REFUSED));
    assert_eq!(
        archive_reference(&archived.row, &archived.request, b"{}", RESTORE, READERS),
        Err(REFUSED)
    );
}

#[test]
fn evidence_is_written_at_most_once() {
    use ArchiveEvidenceNext::*;
    for (kept, tried, next) in [
        (Some(true), false, Kept),
        (Some(true), true, Kept),
        (Some(false), false, Refuse),
        (Some(false), true, Refuse),
        (None, false, Write),
        (None, true, Refuse),
    ] {
        assert_eq!(archive_evidence_next(kept, tried), next);
    }
}

#[test]
fn evidence_is_kept_once_with_the_same_bytes() {
    let (mut archived, verification, receipt) = verified();
    let kept = |archived: &Archived, verification: &[u8]| {
        let (row, request) = (&archived.row, &archived.request);
        evidence_kept(row, request, &archived.bytes, verification, READERS).map(|(_, kept)| kept)
    };
    assert_eq!(kept(&archived, &verification), Ok(None));
    assert_eq!(kept(&archived, b"{}"), Err(REFUSED));
    release(&mut archived, &receipt);
    assert_eq!(kept(&archived, &verification), Ok(None));
    archived.row.insert(RESTORE_EVIDENCE, binary(&verification));
    assert_eq!(kept(&archived, &verification), Ok(Some(true)));
    archived.row.insert(RESTORE_EVIDENCE, binary(b"other"));
    assert_eq!(kept(&archived, &verification), Ok(Some(false)));
    // A kept receipt must prove the same bytes.
    let mut other = receipt;
    other.custody_sha256 = "0".repeat(64);
    release(&mut archived, &other);
    assert_eq!(kept(&archived, &verification), Err(REFUSED));
}

#[test]
fn evidence_binds_the_exact_archive_that_was_read() {
    let (archived, _, _) = verified();
    let (row, parent) = (&archived.row, archived.sandbox());
    let record = row.get_document("record").unwrap();
    let gate = record
        .get_document("lifecycle")
        .and_then(|lifecycle| lifecycle.get_document("retirement_archive"))
        .unwrap();
    let mut expected = doc! {
        "_id": "sbx_archive",
        "status": "retiring",
        "owner": "owner",
        "op_lease": row.get("op_lease").unwrap(),
        "revision": 5_i64,
        "record.lifecycle.retirement_archive": gate,
        ORIGINAL: row.get(ORIGINAL).unwrap(),
        MANIFEST: row.get(MANIFEST).unwrap(),
        RESTORE: row.get(RESTORE).unwrap(),
        RESTORE_EVIDENCE: {"$exists": false},
    };
    assert_eq!(evidence_filter(row, &parent).unwrap(), expected);
    for field in ["status", "record", ORIGINAL, MANIFEST, RESTORE] {
        let mut missing = row.clone();
        missing.remove(field);
        assert_eq!(evidence_filter(&missing, &parent), Err(REFUSED), "{field}");
    }
    let mut unreleased = row.clone();
    unreleased.insert("owner_slot_released", false);
    assert_eq!(evidence_filter(&unreleased, &parent), Err(REFUSED));
    // A historical row without a lease must still have none.
    let mut historical = row.clone();
    historical.remove("op_lease");
    expected.insert("op_lease", Bson::Null);
    assert_eq!(evidence_filter(&historical, &parent).unwrap(), expected);
}

#[test]
fn a_kept_receipt_is_only_replayed() {
    use ArchiveReleaseNext::*;
    for (same, evidence, next) in [
        (Some(true), false, Replay),
        (Some(true), true, ProveReplay),
        (Some(false), false, Refuse),
        (Some(false), true, Refuse),
        (None, false, Release),
        (None, true, Release),
    ] {
        assert_eq!(archive_release_next(same, evidence), next);
    }
}

#[test]
fn an_archive_advances_by_one_revision_outside_a_capture() {
    assert_eq!(archive_successor(false, 0), Some(1));
    assert_eq!(archive_successor(false, 4), Some(5));
    assert_eq!(archive_successor(false, u64::MAX), None);
    assert_eq!(archive_successor(true, 4), None);
}

#[test]
fn only_an_unanswered_commit_is_read_again() {
    use CommitObservation::*;
    let seen = |end: CommitResolution<&str>| archive_commit_seen(&end, Some(7));
    assert_eq!(seen(CommitResolution::Committed), Acknowledged);
    assert_eq!(seen(CommitResolution::Retry("retry")), Rejected);
    assert_eq!(seen(CommitResolution::Failed("failed")), Rejected);
    assert_eq!(seen(CommitResolution::Unknown("lost")), Ambiguous(Some(7)));
    let untimed = archive_commit_seen::<_, u32>(&CommitResolution::Unknown("lost"), None);
    assert_eq!(untimed, Ambiguous(None));
}

#[test]
fn a_commit_stands_only_with_the_same_receipt() {
    let (mut archived, _, receipt) = verified();
    let stands = |archived: &Archived, verified: Option<&RetirementArchiveReceipt>| {
        let (row, request) = (&archived.row, &archived.request);
        commit_stands(row, request, &archived.bytes, verified, READERS)
    };
    assert_eq!(stands(&archived, None), Ok(()));
    assert_eq!(stands(&archived, Some(&receipt)), Err(REFUSED));
    release(&mut archived, &receipt);
    assert_eq!(stands(&archived, None), Ok(()));
    assert_eq!(stands(&archived, Some(&receipt)), Ok(()));
    let mut other = receipt.clone();
    other.verification_sha256 = "0".repeat(64);
    assert_eq!(stands(&archived, Some(&other)), Err(REFUSED));
    archived.request.operation_id = "00000000-0000-4000-8000-000000000002".into();
    assert_eq!(stands(&archived, Some(&receipt)), Err(REFUSED));
}

#[test]
fn the_admitted_record_is_the_one_that_was_digested() {
    let archived = archived(true);
    let record = archived.row.get_document("record").unwrap();
    assert_eq!(
        serialize_to_vec(record).unwrap(),
        serialize_to_vec(&archived.sandbox()).unwrap()
    );
}
