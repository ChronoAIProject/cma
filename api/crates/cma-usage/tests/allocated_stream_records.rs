#![cfg(feature = "reporting")]

use cma_usage::{
    allocated_stream_records::{decode, encode, hash, ResourceSnapshot, Stream},
    allocated_stream_rules::{
        allocated_digest_hex, allocated_resource_receipt, allocated_stream_continuity,
        allocated_stream_initial_position, AllocatedStreamAppend, AllocatedStreamEnd,
    },
};
use mongodb::bson::doc;

#[test]
fn allocated_record_keeps_its_stored_shape() {
    let stream = Stream {
        id: "ABCDEF00-0000-4000-8000-000000000001".into(),
        source_epoch: "abcdef00000040008000000000000002".into(),
        namespace: "namespace".into(),
        owner: "owner".into(),
        owner_issuer: "issuer".into(),
        sandbox_id: "sandbox".into(),
        created_at: 1,
        tracking_started_at: 2,
        capture_start: 3,
        first_revision: 4,
        last_revision: 5,
        last_ended_at: 10,
        complete_lifecycle: false,
        sequence: 0,
        previous_digest: None,
        projected_revision: None,
        resource: ResourceSnapshot::default(),
    };
    let mut document = stream.document().unwrap();
    assert_eq!(
        document,
        doc! {
            "_id": &stream.id,
            "document_schema_version": 1_i64,
            "namespace": "namespace",
            "owner": "owner",
            "sandbox_id": "sandbox",
            "created_at": 1_i64,
            "record": encode(&stream).unwrap(),
        }
    );
    assert_eq!(Stream::read(&document).unwrap(), stream);
    assert_eq!(decode::<Stream>(&document).unwrap(), stream);
    document.insert("extra", "unexpected");
    assert!(Stream::read(&document).is_err());
    document.remove("extra");
    document.insert("owner", "unrelated owner");
    assert!(Stream::read(&document).is_err());
    assert_eq!(decode::<Stream>(&document).unwrap(), stream);
    document.insert("document_schema_version", 2_i64);
    assert!(decode::<Stream>(&document).is_err());
    assert_eq!(
        hash(b"allocated"),
        "1584570866884bb892dbf8bc693d7fbe28203b2ce90ab34642f92ba906781ac2"
    );
    let mut digest = [0; 32];
    digest[0] = 0x0f;
    digest[31] = 0xa0;
    assert_eq!(
        allocated_digest_hex(&digest).as_slice(),
        b"0f000000000000000000000000000000000000000000000000000000000000a0"
    );
}

#[test]
fn allocated_stream_keeps_its_original_cursor() {
    let stored = AllocatedStreamEnd {
        owner: "owner",
        issuer: "issuer",
        tracking_started_at: 3,
        revision: 5,
        ended_at: 10,
    };
    let mut event = AllocatedStreamAppend {
        owner: "owner",
        issuer: "issuer",
        tracking_started_at: 3,
        revision: 6,
        started_at: 10,
    };
    assert!(allocated_stream_continuity(&stored, &event));
    event.revision = 5;
    assert!(!allocated_stream_continuity(&stored, &event));
    event.revision = 6;
    event.started_at = 9;
    assert!(!allocated_stream_continuity(&stored, &event));
    event.started_at = 10;
    event.issuer = "other";
    assert!(!allocated_stream_continuity(&stored, &event));

    let started = allocated_stream_initial_position(true, 2);
    assert_eq!((started.first_revision, started.last_revision), (2, 2));
    assert!(!started.complete_lifecycle);
    assert_eq!(started.sequence, 0);
    assert!(started.previous_digest.is_none() && started.projected_revision.is_none());
    assert!(allocated_stream_initial_position(true, 1).complete_lifecycle);
    let receipt = "original";
    assert_eq!(
        allocated_resource_receipt(false, Some(&receipt)),
        Some(&receipt)
    );
    assert_eq!(allocated_resource_receipt(true, Some(&receipt)), None);
}
