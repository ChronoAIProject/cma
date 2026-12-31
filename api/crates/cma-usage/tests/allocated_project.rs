use cma_usage::{allocated_payload_rules::PayloadResourceFields, allocated_project_rules::*};

#[test]
fn checks_capture_admission() {
    let source = CaptureIdentity {
        transaction: "tx",
        sandbox: "box",
        owner: "owner",
        stream: "stream",
        revision: 5,
    };
    let mut stored = StoredCaptureIdentity {
        transaction: Some("tx"),
        sandbox: Some("box"),
        owner: Some("owner"),
        stream: Some("stream"),
        revision: Some(5),
    };
    assert!(capture_identity(&stored, &source));
    stored.revision = None;
    assert!(!capture_identity(&stored, &source));
    stored.revision = Some(5);
    stored.stream = Some("other");
    assert!(!capture_identity(&stored, &source));
    assert_eq!(capture_is_pending(Some(false)), Some(true));
    assert_eq!(capture_is_pending(Some(true)), Some(false));
    assert_eq!(capture_is_pending(None), None);

    let stream = ProjectionCoordinates {
        owner: "owner",
        sandbox: "box",
        first: 2,
        last: 5,
        projected: Some(3),
    };
    let mut source = ProjectionSource {
        owner: "owner",
        sandbox: "box",
        revision: 5,
        previous: Some(4),
        started: 20,
        ended: 21,
        source_gap: true,
        running: true,
        disk_gib: 1,
        bindings: PayloadResourceFields {
            runtime_id: Some("runtime"),
            runtime_generation: None,
            home_id: None,
            home_generation: None,
        },
    };
    assert_eq!(
        projection_admission(&stream, &source),
        ProjectionAdmission::Hold("source_gap")
    );
    source.source_gap = false;
    assert_eq!(
        projection_admission(&stream, &source),
        ProjectionAdmission::Hold("binding_missing")
    );
    source.ended = source.started;
    assert_eq!(
        projection_admission(&stream, &source),
        ProjectionAdmission::Wait
    );
    source.previous = Some(3);
    assert_eq!(
        projection_admission(&stream, &source),
        ProjectionAdmission::Project
    );
    source.revision = 6;
    assert_eq!(
        projection_admission(&stream, &source),
        ProjectionAdmission::Corrupt
    );
}

#[test]
fn checks_write_plan() {
    assert_eq!(projection_cursor(None), None);
    assert_eq!(projection_cursor(Some(-1)), None);
    assert_eq!(projection_cursor(Some(0)), Some(0));
    assert_eq!(projection_cursor(Some(i64::MAX)), Some(i64::MAX as u64));
    assert_eq!(projection_part(61, 3899, 64), Some(0));
    assert_eq!(projection_part(61, 3900, 64), Some(1));
    assert_eq!(projection_part(61, 59, 64), None);
    assert_eq!(projection_part(61, 3900, 0), None);

    let first = projection_writes(0, 61, 120, false, 5, Some(4));
    assert_eq!(first.opening_part, Some(-1));
    assert_eq!(
        first.steps,
        [
            ProjectionWrite::Evidence,
            ProjectionWrite::UsageOutbox,
            ProjectionWrite::CaptureCursor,
            ProjectionWrite::Stream,
            ProjectionWrite::CompletenessFence,
        ]
    );
    assert_eq!(
        (first.expected_cursor, first.next_cursor, first.complete),
        (61, 120, false)
    );
    assert_eq!(first.projected_revision, Some(4));
    let done = projection_writes(2, 120, 126, true, 5, Some(4));
    assert_eq!(done.opening_part, None);
    assert_eq!(
        (done.expected_cursor, done.next_cursor, done.complete),
        (120, 126, true)
    );
    assert_eq!(done.projected_revision, Some(5));

    assert!(!projection_matched(0));
    assert!(projection_matched(1));
    assert!(!projection_matched(2));
    assert!(projection_payload_size(524_288));
    assert!(!projection_payload_size(524_289));
    assert!(projection_body_retry(true, false));
    assert!(projection_body_retry(false, true));
    assert!(!projection_body_retry(false, false));
    assert_eq!(projection_delay(0), None);
    assert_eq!(projection_delay(1), Some(25));
    assert_eq!(projection_delay(2), Some(50));
    assert_eq!(projection_delay(3), Some(100));
    assert_eq!(projection_delay(4), Some(200));
    assert_eq!(projection_delay(5), None);
    assert_eq!(projection_evidence_count(1, 0), None);
    assert_eq!(projection_evidence_count(3, 1), Some(1));
    assert_eq!(projection_evidence_count(2, 4), Some(2));
    assert_eq!(
        projection_finish::<u8>(ProjectCommit::Committed, false),
        Some(Ok(false))
    );
    assert_eq!(
        projection_finish::<u8>(ProjectCommit::Committed, true),
        Some(Ok(true))
    );
    assert_eq!(projection_finish::<u8>(ProjectCommit::Retry, true), None);
    assert_eq!(
        projection_finish(ProjectCommit::Failed(9u8), true),
        Some(Err(9))
    );
}

#[cfg(feature = "reporting")]
#[test]
fn retained_capture_requires_the_original_identity_and_digest() {
    use cma_types::{SandboxId, SubjectId};
    use cma_usage::{
        allocated_project::read_capture,
        allocated_stream_records::{encode, hash, Captured, ResourceSnapshot},
        sandbox_usage::{Allocation, UsageEvent, UsageEventKind},
    };
    use mongodb::bson::{doc, Bson};

    let capture = Captured {
        stream_id: "stream".into(),
        source: UsageEvent {
            sandbox_id: SandboxId("box".into()),
            owner: SubjectId::new("owner"),
            revision: 5,
            source_seq: 9,
            kind: UsageEventKind::Checkpoint,
            started_at: 60,
            ended_at: 60,
            allocation: Allocation::default(),
            next_allocation: Allocation::default(),
            status: "active".into(),
            quantity: Default::default(),
        },
        previous_revision: Some(4),
        source_gap: false,
        tracking_started_at: 15,
        complete_lifecycle: true,
        resource: ResourceSnapshot::default(),
    };
    let digest = hash(&serde_json::to_vec(&capture).unwrap());
    let row = doc! {
        "_id": "cma-usage:box:5", "document_schema_version": 1_i64, "sandbox_id": "box",
        "owner": "owner", "stream_id": "stream", "revision": 5_i64,
        "record": encode(&capture).unwrap(), "source_digest": &digest,
    };
    assert_eq!(read_capture(&row).unwrap(), capture);
    for field in ["_id", "sandbox_id", "owner", "stream_id", "source_digest"] {
        let mut changed = row.clone();
        changed.insert(field, "other");
        assert!(read_capture(&changed).is_err(), "{field}");
    }
    for revision in [Bson::Int64(4), Bson::Int32(5), Bson::Null] {
        let mut changed = row.clone();
        changed.insert("revision", revision);
        assert!(read_capture(&changed).is_err());
    }
    let mut changed = row;
    let mut changed_record = capture;
    changed_record.source.source_seq = 10;
    changed.insert("record", encode(&changed_record).unwrap());
    assert!(read_capture(&changed).is_err());
}
