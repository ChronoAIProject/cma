//! Agent log values at the BSON and driver boundary.

use cma_core_store::{
    agent_log_reader_rules::AdmissionRead,
    agent_log_storage::{
        fence_prepared_active_head, insert_agent_log_gate,
        publication_admission::{
            fingerprint, insert_admission, rules::DigestKind, Admission, AdmissionKind, GateName,
            GateProof, PublicationIdentity,
        },
        retention_plan::{scan_step, ObservedSchema, ScanStep},
        rollout_slots::Slot,
        write_active_proof, write_audit_evidence,
    },
};
use mongodb::{
    bson::{self, doc, spec::BinarySubtype, Binary, DateTime, Document},
    error::ErrorKind,
};

#[test]
fn retention_releases_only_after_the_last_row_without_a_witness() {
    let legacy = || {
        Some((
            ObservedSchema::Int64(1),
            (false, false, false),
            Some("agt_a"),
        ))
    };
    assert_eq!(scan_step(false, legacy()), ScanStep::Probe("agt_a"));
    assert_eq!(scan_step(true, legacy()), ScanStep::Retain);
    assert_eq!(scan_step(true, None), ScanStep::Retain);
    assert_eq!(scan_step(false, None), ScanStep::Release);
    for kept in [
        (
            ObservedSchema::Int32(2),
            (false, false, false),
            Some("agt_a"),
        ),
        (ObservedSchema::Other, (false, false, false), Some("agt_a")),
        (ObservedSchema::Missing, (false, false, true), Some("agt_a")),
        (ObservedSchema::Missing, (false, false, false), None),
    ] {
        assert_eq!(scan_step(false, Some(kept)), ScanStep::Retain);
    }
}

#[test]
fn every_subtype_code_keeps_its_kind_and_payload() {
    let check = |subtype: BinarySubtype, kind: DigestKind| {
        let value = Binary {
            subtype,
            bytes: vec![subtype.into(), 0, 255],
        };
        let read = fingerprint(&value);
        assert!(read.kind == kind, "{subtype:?}");
        assert_eq!(read.bytes, [u8::from(subtype), 0, 255]);
    };
    for code in 0..=u8::MAX {
        let kind = match code {
            0 => DigestKind::Generic,
            1..=9 => DigestKind::Driver(code),
            10..=127 => DigestKind::Reserved(code),
            128.. => DigestKind::UserDefined(code),
        };
        check(code.into(), kind);
    }
    check(BinarySubtype::Reserved(0), DigestKind::Reserved(0));
    check(BinarySubtype::Reserved(42), DigestKind::Reserved(42));
    check(BinarySubtype::UserDefined(42), DigestKind::UserDefined(42));
}

#[test]
fn every_binary_subtype_stays_distinct() {
    let agent = super::retained_decisions::agent();
    let subtypes = [
        BinarySubtype::Generic,
        BinarySubtype::Function,
        BinarySubtype::BinaryOld,
        BinarySubtype::UuidOld,
        BinarySubtype::Uuid,
        BinarySubtype::Md5,
        BinarySubtype::Encrypted,
        BinarySubtype::Column,
        BinarySubtype::Sensitive,
        BinarySubtype::Vector,
        BinarySubtype::Reserved(0),
        BinarySubtype::Reserved(42),
        BinarySubtype::UserDefined(42),
        BinarySubtype::UserDefined(128),
    ];
    let request = |subtype| PublicationIdentity {
        key: "key".into(),
        fingerprint: Binary {
            subtype,
            bytes: vec![7; 32],
        },
        appended_at: "2026-01-01T00:00:00Z".into(),
    };
    for (row, stored) in subtypes.into_iter().enumerate() {
        assert_eq!(request(stored).validate().is_ok(), row == 0, "{stored:?}");
        let admission = Admission {
            id: "id".into(),
            format_version: 1,
            agent_id: agent.id.as_str().into(),
            incarnation: "creation".into(),
            owner: agent.owner.as_str().into(),
            publication_key: "key".into(),
            fingerprint: request(stored).fingerprint,
            appended_at: "2026-01-01T00:00:00Z".into(),
            expected_agent_revision: 0,
            expected_seq: 0,
            admitted_at: "2026-01-01T00:00:01Z".into(),
            kind: AdmissionKind::Activation,
            writer_gate: GateProof {
                name: GateName::Segments,
                revision: 1,
            },
            recovery_gate: None,
        };
        for (column, requested) in subtypes.into_iter().enumerate() {
            let read = admission.binding(&agent, "creation", &request(requested));
            let expected = if row == column {
                AdmissionRead::Current
            } else {
                AdmissionRead::Conflict
            };
            assert_eq!(read, expected, "{stored:?} {requested:?}");
        }
    }
}

#[test]
fn a_stored_slot_and_gate_proof_keep_their_exact_shape() {
    let slot = Slot {
        holder: "worker".into(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![7; 32],
        },
        fence: 9,
        expires_at: DateTime::from_millis(121_000),
    };
    let row = doc! {
        "holder": "worker", "fingerprint": slot.fingerprint.clone(),
        "fence": 9_i64, "expires_at": slot.expires_at,
    };
    assert_eq!(bson::serialize_to_document(&slot).unwrap(), row);
    let bytes = bson::serialize_to_vec(&slot).unwrap();
    assert_eq!(
        bson::deserialize_from_slice::<Document>(&bytes).unwrap(),
        row
    );
    assert_eq!(bson::deserialize_from_slice::<Slot>(&bytes).unwrap(), slot);
    assert_eq!(
        bson::deserialize_from_document::<Slot>(row.clone()).unwrap(),
        slot
    );
    for field in ["holder", "fingerprint", "fence", "expires_at"] {
        let mut missing = row.clone();
        missing.remove(field);
        assert!(bson::deserialize_from_document::<Slot>(missing).is_err());
    }

    let proof = GateProof {
        name: GateName::CapacityRecovery,
        revision: 2,
    };
    let row = doc! {"name": "agent_log_capacity_recovery_v1", "revision": 2_i64};
    assert_eq!(bson::serialize_to_document(&proof).unwrap(), row);
    assert_eq!(
        bson::deserialize_from_document::<GateProof>(row.clone()).unwrap(),
        proof
    );
    let mut unknown = row;
    unknown.insert("other", 1);
    assert!(bson::deserialize_from_document::<GateProof>(unknown).is_err());
}

#[tokio::test]
async fn driver_writes_return_the_drivers_own_error() {
    let client = mongodb::Client::with_uri_str(
        "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50",
    )
    .await
    .unwrap();
    let database = client.database("agent_log_fixture");
    let mut session = client.start_session().await.unwrap();
    let row = doc! {"_id": "row"};
    let heads = database.collection::<Document>("heads");
    let errors = [
        write_audit_evidence(&database, vec![row.clone()], &mut session)
            .await
            .unwrap_err(),
        write_active_proof(&database, row.clone(), row.clone(), &mut session)
            .await
            .unwrap_err(),
        fence_prepared_active_head(&heads, row.clone(), &mut session)
            .await
            .unwrap_err(),
        insert_agent_log_gate(&database, row.clone(), &mut session)
            .await
            .unwrap_err(),
        insert_admission(&database, row, &mut session)
            .await
            .unwrap_err(),
    ];
    for error in errors {
        assert!(
            matches!(*error.kind, ErrorKind::ServerSelection { .. }),
            "{error}"
        );
    }
}
