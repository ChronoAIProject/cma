use cma_usage::{measured_prepare_rules::MeasuredPrepareResource, measured_publication_rules::*};

fn head() -> MeasuredPublicationHead<'static> {
    MeasuredPublicationHead {
        fact_id: "retained-fact",
        revision: 3,
        event_id: "retained-event",
        digest: "published-event-digest",
        evidence_id: "retained-evidence",
        input_digest: "result",
        resource: MeasuredPrepareResource {
            runtime_id: Some("runtime"),
            runtime_generation: Some(4),
            home_id: Some("home"),
            home_generation: Some("generation"),
        },
    }
}

#[test]
fn equal_result_digest_does_not_reconcile_different_head() {
    let retained = head();
    let changed_evidence = MeasuredPublicationHead {
        evidence_id: "other",
        ..retained
    };
    let changed_runtime = MeasuredPublicationHead {
        resource: MeasuredPrepareResource {
            runtime_generation: Some(5),
            ..retained.resource
        },
        ..retained
    };
    assert!(measured_publication_same_head(
        Some(retained),
        Some(retained)
    ));
    assert!(!measured_publication_same_head(
        Some(retained),
        Some(changed_evidence)
    ));
    assert!(!measured_publication_same_head(
        Some(retained),
        Some(changed_runtime)
    ));
    assert!(measured_publication_same_head(None, None));
    assert!(!measured_publication_same_head(Some(retained), None));
}

#[test]
fn held_and_retained_repair_keep_the_original_publication_order() {
    let retained = Some(head());
    let plan = |proposed, hold, advance| {
        measured_publication_plan(retained, retained, proposed, hold, advance).unwrap()
    };
    assert_eq!(
        plan(Some("result"), None, true),
        MeasuredPublicationPlan {
            retain_manifest: false,
            write: MeasuredPublicationWrite::Unchanged,
            stage_hold: false,
        }
    );
    assert_eq!(
        plan(Some("result"), None, false),
        MeasuredPublicationPlan {
            retain_manifest: true,
            write: MeasuredPublicationWrite::Unchanged,
            stage_hold: false,
        }
    );
    assert_eq!(
        plan(Some("result"), Some("gap"), true),
        MeasuredPublicationPlan {
            retain_manifest: true,
            write: MeasuredPublicationWrite::Hold,
            stage_hold: true,
        }
    );
    assert_eq!(plan(None, None, true).write, MeasuredPublicationWrite::Fact);
    assert!(measured_publication_plan(retained, None, Some("result"), Some("gap"), true).is_none());
}

#[test]
fn lease_fences_the_exact_stream_record() {
    let original = MeasuredPublicationStream {
        id: "stream",
        source: "source",
        epoch: "epoch",
        namespace: "namespace",
        owner: "owner",
        issuer: "issuer",
        sandbox: "sandbox",
        capture: 120,
        tracking: 60,
        next: 480,
        replay: 420,
        replay_turn: true,
        sequence: 4,
        previous: Some("retained"),
    };
    assert!(measured_publication_same_stream(&original, &original));
    let changed = MeasuredPublicationStream {
        replay_turn: false,
        ..original
    };
    assert!(!measured_publication_same_stream(&original, &changed));
    let changed = MeasuredPublicationStream {
        previous: None,
        ..original
    };
    assert!(!measured_publication_same_stream(&original, &changed));
    let changed = MeasuredPublicationStream {
        issuer: "different",
        ..original
    };
    assert!(!measured_publication_same_stream(&original, &changed));
}

#[test]
fn publication_preserves_forward_replay_and_repair_cursors() {
    let before = MeasuredPublicationPositions {
        next: 480,
        replay: 420,
        replay_turn: true,
    };
    let update = |minute, capture, replay, advance| {
        measured_publication_positions(before, minute, capture, 2_592_180, replay, advance)
    };
    assert_eq!(update(420, 120, true, false), before);
    assert_eq!(
        update(420, 120, true, true),
        MeasuredPublicationPositions {
            next: 480,
            replay: 180,
            replay_turn: false
        }
    );
    assert_eq!(update(420, 240, true, true).replay, 240);
    assert_eq!(update(300, 120, true, true).replay, 360);
    assert_eq!(
        update(480, 120, false, true),
        MeasuredPublicationPositions {
            next: 540,
            replay: 420,
            replay_turn: true
        }
    );
}

#[test]
fn completeness_reads_existing_chain_only_when_switch_is_off() {
    use MeasuredCompletenessRoute::{ReadRetained, Skip, Stage};
    use MeasuredPublicationWrite::{Fact, Hold, Unchanged};
    assert_eq!(measured_publication_completeness(Hold, true), Skip);
    assert_eq!(measured_publication_completeness(Hold, false), Skip);
    assert_eq!(measured_publication_completeness(Fact, true), Stage);
    assert_eq!(
        measured_publication_completeness(Unchanged, false),
        ReadRetained
    );
}

#[test]
fn manifest_retention_requires_every_coordinate_and_byte() {
    use MeasuredRetention::{Insert, Refuse, Retain};
    let expected = MeasuredManifestRecord {
        id: "id",
        stream: "stream",
        owner: "owner",
        sandbox: "sandbox",
        digest: "digest",
        bytes: b"retained",
    };
    let stored = MeasuredStoredManifest {
        fields: 9,
        id: Some("id"),
        version: Some(1),
        stream: Some("stream"),
        owner: Some("owner"),
        sandbox: Some("sandbox"),
        source: Some("digest"),
        part: Some(0),
        digest: Some("digest"),
        bytes: Some(b"retained"),
    };
    assert_eq!(measured_publication_retention(None, &expected), Insert);
    assert_eq!(
        measured_publication_retention(Some(&stored), &expected),
        Retain
    );
    for other in [
        MeasuredStoredManifest {
            owner: None,
            ..stored
        },
        MeasuredStoredManifest {
            fields: 10,
            ..stored
        },
        MeasuredStoredManifest {
            source: Some("different"),
            ..stored
        },
        MeasuredStoredManifest {
            bytes: Some(b"retaineD"),
            ..stored
        },
    ] {
        assert_eq!(
            measured_publication_retention(Some(&other), &expected),
            Refuse
        );
    }
}

#[test]
fn append_keeps_event_id_and_signed_sequence_error_order() {
    assert_eq!(measured_publication_append(0, Some("")), Ok(("", 1)));
    assert_eq!(
        measured_publication_append(i64::MAX as u64 - 1, Some("event")),
        Ok(("event", i64::MAX))
    );
    assert_eq!(
        measured_publication_append(i64::MAX as u64, None),
        Err(MeasuredAppendError::EventId)
    );
    assert_eq!(
        measured_publication_append(i64::MAX as u64, Some("event")),
        Err(MeasuredAppendError::Sequence)
    );
}

#[test]
fn only_the_first_fact_opens_the_stream() {
    use MeasuredPublicationWrite::{Fact, Hold, Unchanged};
    assert!(measured_publication_opening(Fact, 0));
    assert!(!measured_publication_opening(Fact, 1));
    assert!(!measured_publication_opening(Hold, 0));
    assert!(!measured_publication_opening(Unchanged, 0));
}
