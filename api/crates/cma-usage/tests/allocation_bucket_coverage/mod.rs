#![cfg(feature = "reporting")]

use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    allocation_buckets::{build_covered, DayBucket, DAY, HOUR},
    sandbox_metrics::{MetricsError, Range},
    sandbox_usage::{Allocation, SandboxUsage, UsageEvent, UsageEventKind},
};

// Keep the fixture at the stored watermark so zero-duration and overlap cases
// exercise both boundary reuse and raw replay without changing the source row.
fn source() -> SandboxUsage {
    SandboxUsage {
        sandbox_id: SandboxId("bucket-sandbox".into()),
        owner: SubjectId("bucket-owner".into()),
        name: String::new(),
        status: "active".into(),
        allocation: Allocation::default(),
        created_at: 0,
        tracking_started_at: 0,
        last_observed_at: HOUR,
        source_seq: 5,
        source_revision: 5,
        revision: 5,
        has_started: true,
        complete_lifecycle: true,
        totals: Default::default(),
    }
}

fn observation(state: &SandboxUsage, revision: u64, from: u64, to: u64) -> UsageEvent {
    UsageEvent {
        sandbox_id: state.sandbox_id.clone(),
        owner: state.owner.clone(),
        revision,
        source_seq: revision,
        kind: UsageEventKind::Checkpoint,
        started_at: from,
        ended_at: to,
        allocation: state.allocation.clone(),
        next_allocation: state.allocation.clone(),
        status: state.status.clone(),
        quantity: Default::default(),
    }
}

#[test]
fn coverage_preserves_stored_scope_and_the_exact_append_cut() {
    let initial = source();
    let range = Range { from: 0, to: HOUR };
    let event = observation(&initial, 5, range.from, range.to);
    let bucket = build_covered(&initial, &[event], range, DAY).unwrap();
    let document = bucket.document().unwrap();
    let boundary: mongodb::bson::Document = mongodb::bson::deserialize_from_slice(
        document.get_binary_generic("boundary_record").unwrap(),
    )
    .unwrap();
    let encoded_event = boundary
        .get_document("input")
        .unwrap()
        .get_array("events")
        .unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(
        encoded_event.keys().map(String::as_str).collect::<Vec<_>>(),
        ["revision", "kind", "started_at", "ended_at", "allocation"]
    );
    assert_eq!(encoded_event.get_i64("revision").unwrap(), 5);
    let evidence: mongodb::bson::Document = mongodb::bson::deserialize_from_slice(
        document
            .get_binary_generic("revision_evidence_record")
            .unwrap(),
    )
    .unwrap();
    let continuity = evidence
        .get_document("allocation")
        .unwrap()
        .get_document("continuity")
        .unwrap();
    assert_eq!(
        continuity.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "boundary",
            "from",
            "to",
            "observed",
            "with_start",
            "at_start",
            "tail_revision"
        ]
    );
    let observed = continuity.get_document("observed").unwrap();
    assert_eq!(
        observed.keys().map(String::as_str).collect::<Vec<_>>(),
        ["first", "last", "broken"]
    );
    let first = observed.get_document("first").unwrap();
    assert_eq!(
        first.keys().map(String::as_str).collect::<Vec<_>>(),
        ["revision", "start", "end"]
    );
    assert_eq!(first.get_i64("revision").unwrap(), 5);
    let continuity_before = bucket.total().projection.continuity;
    let bucket = DayBucket::read_boundary(&document).unwrap();
    assert_eq!(bucket.total().projection.continuity, continuity_before);
    assert!(bucket.boundary_prepared(&initial));
    assert!(bucket.project_boundary(&initial, range).unwrap().is_some());

    let mut foreign = initial.clone();
    foreign.owner = SubjectId("another-owner".into());
    assert!(matches!(
        bucket.project_boundary(&foreign, range),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        bucket.project_boundary(
            &initial,
            Range {
                from: HOUR,
                to: HOUR
            }
        ),
        Err(MetricsError::Unavailable)
    ));

    let mut live = initial.clone();
    live.revision = 6;
    live.source_seq = 6;
    live.last_observed_at += HOUR;
    assert!(!bucket.boundary_prepared(&live));
    assert_eq!(bucket.delta_revision(&live, range).unwrap(), Some(5));

    let append_range = Range {
        from: 0,
        to: 2 * HOUR,
    };
    let clean = observation(&live, 6, HOUR, 2 * HOUR);
    assert!(bucket
        .project_delta(&live, &[clean.clone()], append_range)
        .unwrap()
        .is_some());
    let overlaps = observation(&live, 6, HOUR - 1, 2 * HOUR);
    assert!(bucket
        .project_delta(&live, &[overlaps.clone()], append_range)
        .unwrap()
        .is_none());
    assert!(matches!(
        bucket.project_delta(&live, &[overlaps, clean], append_range),
        Err(MetricsError::Unavailable)
    ));
}

#[test]
fn malformed_boundary_envelopes_cannot_borrow_another_summary() {
    let state = source();
    let range = Range { from: 0, to: HOUR };
    let bucket = build_covered(&state, &[observation(&state, 5, 0, HOUR)], range, DAY).unwrap();
    let document = bucket.document().unwrap();
    let mut digest_only = document.clone();
    digest_only.remove("boundary_record");
    assert!(matches!(
        DayBucket::read_boundary(&digest_only),
        Err(MetricsError::Unavailable)
    ));
    let mut mismatched = document.clone();
    mismatched.insert("boundary_sha256", "different retained digest");
    assert!(matches!(
        DayBucket::read_boundary(&mismatched),
        Err(MetricsError::Unavailable)
    ));
    let mut oversized = document.clone();
    oversized.insert(
        "boundary_record",
        mongodb::bson::Binary {
            subtype: mongodb::bson::spec::BinarySubtype::Generic,
            bytes: vec![0; 2_097_153],
        },
    );
    assert!(matches!(
        DayBucket::read_boundary(&oversized),
        Err(MetricsError::Busy)
    ));
    let mut missing = document;
    missing.remove("boundary_record");
    missing.remove("boundary_sha256");
    assert!(!DayBucket::read_boundary(&missing).unwrap().has_boundary());
}

#[test]
fn retained_day_covers_only_compatible_source_heads() {
    let mut initial = source();
    initial.last_observed_at = DAY;
    let day = Range { from: 0, to: DAY };
    let bucket = build_covered(&initial, &[observation(&initial, 5, 0, DAY)], day, DAY).unwrap();
    assert!(bucket.validate_source(&initial).unwrap());

    let mut changed = initial.clone();
    changed.allocation.memory_mib = 65;
    assert!(matches!(
        bucket.validate_source(&changed),
        Err(MetricsError::Unavailable)
    ));
    changed = initial.clone();
    changed.complete_lifecycle = false;
    assert!(matches!(
        bucket.validate_source(&changed),
        Err(MetricsError::Unavailable)
    ));
    changed.revision += 1;
    assert!(!bucket.validate_source(&changed).unwrap());
    changed.complete_lifecycle = true;
    assert!(bucket.validate_source(&changed).unwrap());
    changed.last_observed_at -= 1;
    assert!(matches!(
        bucket.validate_source(&changed),
        Err(MetricsError::Unavailable)
    ));

    let tail = Range { from: 0, to: HOUR };
    let early = source();
    let mut projected = early.clone();
    projected.last_observed_at = HOUR / 2;
    let with_tail = build_covered(
        &projected,
        &[observation(&projected, 5, 0, HOUR / 2)],
        tail,
        DAY,
    )
    .unwrap();
    assert_eq!(
        with_tail.total().projection.period.projected_tail_seconds,
        HOUR / 2
    );
    projected.revision += 1;
    assert!(!with_tail.validate_source(&projected).unwrap());
}

#[test]
fn boundary_capture_and_validation_preserve_revision_evidence() {
    use mongodb::bson::{spec::BinarySubtype, Binary, Document};
    use sha2::{Digest, Sha256};

    let mut state = source();
    state.revision = 6;
    let range = Range { from: 0, to: HOUR };
    let mut created = observation(&state, 5, 0, 0);
    created.kind = UsageEventKind::Created;
    let checkpoint = observation(&state, 6, 0, HOUR);
    let bucket = build_covered(&state, &[created.clone(), checkpoint.clone()], range, DAY).unwrap();
    let document = bucket.document().unwrap();
    let mut boundary: Document = mongodb::bson::deserialize_from_slice(
        document.get_binary_generic("boundary_record").unwrap(),
    )
    .unwrap();
    let events = boundary
        .get_document_mut("input")
        .unwrap()
        .get_array_mut("events")
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0]
            .as_document()
            .unwrap()
            .get_i64("revision")
            .unwrap(),
        6,
    );
    events.push(events[0].clone());
    let bytes = mongodb::bson::serialize_to_vec(&boundary).unwrap();
    let mut malformed = document;
    malformed.insert("boundary_sha256", format!("{:x}", Sha256::digest(&bytes)));
    malformed.insert(
        "boundary_record",
        Binary {
            subtype: BinarySubtype::Generic,
            bytes,
        },
    );
    assert!(matches!(
        DayBucket::read_boundary(&malformed),
        Err(MetricsError::Unavailable)
    ));

    let mut foreign = checkpoint;
    foreign.owner = SubjectId("foreign-owner".into());
    let bucket = build_covered(&state, &[created, foreign], range, DAY).unwrap();
    assert!(bucket.project_boundary(&state, range).unwrap().is_none());
}

#[test]
fn publication_preserves_legacy_version_and_source_fences() {
    let state = source();
    let short = Range { from: 0, to: HOUR };
    let long = Range {
        from: 0,
        to: 2 * HOUR,
    };
    let history = [observation(&state, 5, 0, HOUR)];
    let prior = build_covered(&state, &history, long, DAY).unwrap();
    let next = build_covered(&state, &history, short, DAY).unwrap();
    let prior_record = prior.document().unwrap();
    let next_record = next.document().unwrap();
    assert!(!prior
        .may_replace(&next, &prior_record, &next_record)
        .unwrap());

    let mut altered = state.clone();
    altered.allocation.memory_mib = 256;
    let mismatched = build_covered(&altered, &history, short, DAY).unwrap();
    assert!(matches!(
        next.may_replace(&mismatched, &next_record, &mismatched.document().unwrap()),
        Err(MetricsError::Unavailable)
    ));

    let mut changed_digest = next_record.clone();
    changed_digest.insert("content_sha256", "changed");
    let mut old = next_record.clone();
    old.insert("projection_version", 2_i32);
    assert!(next.may_replace(&next, &old, &changed_digest).unwrap());
    old.insert("projection_version", 2_i64);
    assert!(matches!(
        next.may_replace(&next, &old, &changed_digest),
        Err(MetricsError::Unavailable)
    ));
}

#[test]
fn publication_preserves_equal_coverage_digest_fence() {
    let state = source();
    let range = Range { from: 0, to: HOUR };
    let history = [observation(&state, 5, 0, HOUR)];
    let bucket = build_covered(&state, &history, range, DAY).unwrap();
    let document = bucket.document().unwrap();
    assert!(document.get_str("revision_evidence_sha256").is_ok());
    let retained = DayBucket::read(&document).unwrap();
    assert!(retained.may_replace(&bucket, &document, &document).unwrap());

    let mut changed = document.clone();
    changed.insert("revision_evidence_sha256", "changed");
    assert!(matches!(
        retained.may_replace(&bucket, &document, &changed),
        Err(MetricsError::Unavailable)
    ));
    changed.remove("revision_evidence_sha256");
    assert!(matches!(
        retained.may_replace(&bucket, &document, &changed),
        Err(MetricsError::Unavailable)
    ));

    assert!(retained.may_replace(&bucket, &changed, &changed).unwrap());

    let mut changed_content = document.clone();
    changed_content.insert("content_sha256", "changed");
    assert!(matches!(
        retained.may_replace(&bucket, &document, &changed_content),
        Err(MetricsError::Unavailable)
    ));

    changed.insert("revision_evidence_sha256", 7_i32);
    assert!(retained.may_replace(&bucket, &changed, &changed).unwrap());
    assert!(matches!(
        retained.may_replace(&bucket, &changed, &document),
        Err(MetricsError::Unavailable)
    ));
    let mut legacy = document.clone();
    legacy.insert("projection_version", 2_i32);
    assert!(retained.may_replace(&bucket, &legacy, &changed).unwrap());
    let wider = build_covered(
        &state,
        &history,
        Range {
            from: 0,
            to: 2 * HOUR,
        },
        DAY,
    )
    .unwrap();
    assert!(retained
        .may_replace(&wider, &document, &wider.document().unwrap())
        .unwrap());
}

#[test]
fn retained_summary_checks_bson_width_and_exact_byte_binding() {
    let state = source();
    let range = Range { from: 0, to: HOUR };
    let bucket = build_covered(&state, &[observation(&state, 5, 0, HOUR)], range, DAY).unwrap();
    let document = bucket.document().unwrap();
    assert!(DayBucket::read(&document).is_ok());

    let mut wrong_width = document.clone();
    wrong_width.insert("day", 0_i32);
    assert!(matches!(
        DayBucket::read(&wrong_width),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        DayBucket::read_summary(&wrong_width),
        Err(MetricsError::Unavailable)
    ));

    use mongodb::bson::{spec::BinarySubtype, Binary, Bson};
    let mut wrong_subtype = document.clone();
    let payload = wrong_subtype
        .get_binary_generic("summary_record")
        .unwrap()
        .clone();
    wrong_subtype.insert(
        "summary_record",
        Bson::Binary(Binary {
            subtype: BinarySubtype::BinaryOld,
            bytes: payload,
        }),
    );
    assert!(matches!(
        DayBucket::read(&wrong_subtype),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        DayBucket::read_summary(&wrong_subtype),
        Err(MetricsError::Unavailable)
    ));
}

#[test]
fn retained_rollup_binds_exact_interval_and_live_source() {
    use cma_usage::sandbox_metrics::allocation::project;
    use cma_usage::usage_rollups::{cache_update, match_cached_rollup};
    use mongodb::bson::{doc, Bson};

    let mut live = source();
    live.last_observed_at = 86_460;
    live.created_at = 86_400;
    live.tracking_started_at = 86_400;
    let interval = Range {
        from: 86_400,
        to: 86_460,
    };
    let history = [observation(&live, 5, 86_400, 86_460)];
    let projection = project(&live, &history, interval);
    let update = cache_update(&live, interval, &projection).unwrap();
    assert_eq!(
        update.get_document("q").unwrap(),
        &doc! { "_id": "bucket-sandbox:86400" }
    );
    let replace = update.get_array("u").unwrap()[0]
        .as_document()
        .unwrap()
        .get_document("$replaceWith")
        .unwrap()
        .get_array("$cond")
        .unwrap();
    assert_eq!(
        replace.first(),
        Some(&Bson::Document(doc! { "$or": [
            {"$eq": [{"$type": "$record"}, "missing"] },
            {"$lt": ["$record.source_watermark", 5_i64] },
            {"$and": [
                {"$eq": ["$record.source_watermark", 5_i64] },
                {"$in": ["$record.schema_version", [1_i32, 2_i32]] },
            ] },
        ] }))
    );
    assert_eq!(replace.last(), Some(&Bson::String("$$ROOT".into())));
    let record = replace[1]
        .as_document()
        .unwrap()
        .get_document("$literal")
        .unwrap();
    assert_eq!(record.get_i64("day").unwrap(), 86_400);
    assert!(record.get_bool("revision_start_closed").unwrap());

    let mut wrong_owner = live.clone();
    wrong_owner.owner = SubjectId("wrong-owner".into());
    let mut newer = live.clone();
    newer.revision = 6;
    newer.name = "first compatible".into();
    let states = [wrong_owner, newer, live];
    let (_, selected, retained) = match_cached_rollup(record, &states, &[interval])
        .unwrap()
        .unwrap();
    assert_eq!(selected.name, "first compatible");
    assert_eq!(selected.revision, 6);
    assert!(retained.period.complete);
    assert_eq!(retained.period.unknown_seconds, 0);
    assert!(match_cached_rollup(
        record,
        &states,
        &[Range {
            from: 86_401,
            to: 86_460
        }]
    )
    .unwrap()
    .is_none());

    let mut corrupt = record.clone();
    corrupt.insert("revision_evidence", true);
    assert!(matches!(
        match_cached_rollup(&corrupt, &states, &[interval]),
        Err(MetricsError::Unavailable)
    ));
    corrupt
        .get_document_mut("record")
        .unwrap()
        .insert("schema_version", 2_i64);
    assert!(match_cached_rollup(&corrupt, &states, &[interval])
        .unwrap()
        .is_none());
}

#[test]
fn retained_rollup_rejects_projected_tail_at_the_wrong_head() {
    use cma_usage::sandbox_metrics::allocation::project;
    use cma_usage::usage_rollups::{cache_update, match_cached_rollup};

    let mut live = source();
    live.last_observed_at = 10;
    live.allocation.running = true;
    live.allocation.cpu_millis = 100;
    let interval = Range { from: 0, to: 60 };
    let history = [observation(&live, 5, 0, 10)];
    let projection = project(&live, &history, interval);
    assert_eq!(projection.period.uptime_seconds, 60.0);
    assert_eq!(projection.period.projected_tail_seconds, 50);
    let update = cache_update(&live, interval, &projection).unwrap();
    let record = update.get_array("u").unwrap()[0]
        .as_document()
        .unwrap()
        .get_document("$replaceWith")
        .unwrap()
        .get_array("$cond")
        .unwrap()[1]
        .as_document()
        .unwrap()
        .get_document("$literal")
        .unwrap();
    let mut terminal = live.clone();
    terminal.status = "retired".into();
    let mut newer = live.clone();
    newer.revision += 1;
    let mut older = live.clone();
    older.revision -= 1;
    assert!(
        match_cached_rollup(record, &[terminal, newer, older], &[interval])
            .unwrap()
            .is_none()
    );
    let states = [live];
    let (_, _, retained) = match_cached_rollup(record, &states, &[interval])
        .unwrap()
        .unwrap();
    assert_eq!(retained.period.projected_tail_seconds, 50);
    assert_eq!(retained.without_tail.unwrap().unknown_seconds, 50);
}
