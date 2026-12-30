use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    completeness_contract::{Basis, Coverage, Dimension, Interval, Number, Resource, Statement},
    sandbox_usage::{Allocation, UsageEvent, UsageEventKind},
    usage_export::{
        completeness::{
            coverage, event_fact, fact_reference, head_id, millis, outbox_id, outcome_id,
            plan_outcome, plan_publication, read_retained, resource, retry_bounds, retry_id,
            MinuteOutcome, Publication, RetryUpdate,
        },
        records::{Captured, ResourceSnapshot},
        EvidenceError, FrozenUsageEvent,
    },
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime};
use serde_json::json;

const SOURCE: &str = "00000000-0000-4000-8000-000000000001";
const MINUTE: u64 = 1_795_132_800;
const FIRST_ID: &str = "746badc6-4471-491b-8b1f-c4decd09a6b3";
const FIRST_DIGEST: &str = "ee6ee1e257faeb70294675e27a83b956c8a383eab963034bb188cc84840c4e86";
const SEMANTIC: &str = "77a1de6c60bb52aa40ed8deeca8441616c9c47d9fd9031aa8fe2c1b32ba9a3bb";
const FULL_MINUTE: &[u8] =
    include_bytes!("../fixtures/cma_minute_completeness_v1/full-minute.canonical.json");

#[test]
fn completeness_publication_preserves_bytes_and_predecessor() {
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(
        head_id("abc", "stream", 60, Basis::Allocated),
        doc! {"usage_completeness_head_v1": format!("{abc}/stream/000000000000003c/Allocated")}
    );
    assert_eq!(
        outbox_id("abc", "statement"),
        doc! {"usage_completeness_outbox_v1": format!("{abc}/statement")}
    );
    assert_eq!(millis(60), Ok(Number(60_000)));
    assert_eq!(
        millis(9_223_372_036_854_775),
        Ok(Number(9_223_372_036_854_775_000))
    );
    assert_eq!(millis(9_223_372_036_854_776), Err(EvidenceError::Corrupt));

    let statement = Statement::from_value(serde_json::from_slice(FULL_MINUTE).unwrap()).unwrap();
    let namespace = "91c4f3feaddde81cd7dbcfffed4e6442b94c6991a65eac6a8d509e7499a91de3";
    let id = doc! {"usage_completeness_head_v1": format!("{namespace}/{SOURCE}/000000006aff8d80/Allocated")};
    let Publication::Write {
        outbox,
        head,
        insert_head,
    } = plan_publication(statement.clone(), SOURCE, MINUTE, &id, None).unwrap()
    else {
        panic!("first publication did not produce both writes");
    };
    let first_bytes = std::str::from_utf8(FULL_MINUTE)
        .unwrap()
        .replace("00000000-0000-4000-8000-000000000201", FIRST_ID)
        .into_bytes();
    let canonical = Binary {
        subtype: BinarySubtype::Generic,
        bytes: first_bytes,
    };
    assert!(insert_head);
    assert_eq!(
        outbox,
        doc! {
            "_id": {"usage_completeness_outbox_v1": format!("{namespace}/{FIRST_ID}")},
            "document_schema_version": 1_i64,
            "canonical": &canonical,
            "digest": FIRST_DIGEST,
            "status": "pending",
            "generation": 0_i64,
        }
    );
    assert_eq!(
        head,
        doc! {
            "_id": &id,
            "document_schema_version": 1_i64,
            "canonical": &canonical,
            "digest": FIRST_DIGEST,
            "semantic": SEMANTIC,
            "revision": 1_i64,
        }
    );
    assert_eq!(read_retained(&head).unwrap().statement_id, FIRST_ID);
    let mut corrupt = head.clone();
    corrupt.insert("digest", "unrelated");
    assert!(matches!(
        read_retained(&corrupt),
        Err(EvidenceError::Corrupt)
    ));

    let mut replay = statement.clone();
    replay.positions.clear();
    replay.previous_statement_digest = Some("invalid".into());
    replay.revision = Number(0);
    assert!(matches!(
        plan_publication(
            replay,
            SOURCE,
            MINUTE,
            &id,
            Some(&doc! {"semantic": SEMANTIC})
        ),
        Ok(Publication::Unchanged)
    ));

    let mut successor = statement.clone();
    successor.owner.kind = "unresolved".into();
    let Publication::Write {
        outbox,
        head: next,
        insert_head,
    } = plan_publication(successor.clone(), SOURCE, MINUTE, &id, Some(&head)).unwrap()
    else {
        panic!("changed owner reference did not produce a successor");
    };
    assert!(!insert_head);
    assert_eq!(next.get_i64("revision").unwrap(), 2);
    assert_eq!(
        outbox.get_str("digest").unwrap(),
        "f63c00531b62b6c9f39d9ed59d7e49c471ccddd96d418d8e3071da8e76f0a2e1"
    );
    assert_eq!(
        outbox.get_binary_generic("canonical").unwrap(),
        next.get_binary_generic("canonical").unwrap()
    );
    let next = read_retained(&next).unwrap();
    assert_eq!(next.statement_id, "91b9a248-8b00-451d-9bf5-ba5510f95081");
    assert_eq!(
        next.previous_statement_digest.as_deref(),
        Some(FIRST_DIGEST)
    );

    for stored in [
        doc! {"revision": 1_i32, "digest": FIRST_DIGEST},
        doc! {"revision": -2_i64, "digest": FIRST_DIGEST},
        doc! {"revision": -1_i64, "digest": FIRST_DIGEST},
        doc! {"revision": 0_i64, "digest": FIRST_DIGEST},
        doc! {"revision": i64::MAX, "digest": FIRST_DIGEST},
        doc! {"revision": 1_i64},
    ] {
        assert!(
            matches!(
                plan_publication(successor.clone(), SOURCE, MINUTE, &id, Some(&stored)),
                Err(EvidenceError::Corrupt)
            ),
            "{stored:?}"
        );
    }

    let mut largest_revision = head.clone();
    largest_revision.insert("revision", i64::MAX - 1);
    let Publication::Write { head: last, .. } =
        plan_publication(successor, SOURCE, MINUTE, &id, Some(&largest_revision)).unwrap()
    else {
        panic!("last signed revision was refused");
    };
    assert_eq!(last.get_i64("revision").unwrap(), i64::MAX);

    let mut large = statement;
    let compute = Resource {
        id: "r".repeat(256),
        generation: "g".repeat(256),
    };
    let home = Resource {
        id: "h".repeat(256),
        generation: "g".repeat(256),
    };
    let first_slice = large.timeline.remove(0);
    let first_contributions = std::mem::take(&mut large.contributions);
    large.capture_revision = Number(256);
    large.projected_revision = Number(256);
    for index in 0..256 {
        let start = MINUTE * 1_000 + index * 234;
        let interval = Interval {
            start_ms: Number(start),
            end_ms: Number(if index == 255 {
                MINUTE * 1_000 + 60_000
            } else {
                start + 234
            }),
        };
        let mut slice = first_slice.clone();
        slice.interval = interval.clone();
        slice.source_revision = Number(index + 1);
        slice.compute = Some(compute.clone());
        slice.home = Some(home.clone());
        large.timeline.push(slice);
        for contribution in &first_contributions {
            let mut row = contribution.clone();
            row.interval = interval.clone();
            row.resource = if row.dimension == Dimension::Disk {
                home.clone()
            } else {
                compute.clone()
            };
            large.contributions.push(row);
        }
    }
    large.validate().unwrap();
    assert!(matches!(
        plan_publication(large, SOURCE, MINUTE, &id, None),
        Ok(Publication::Oversized)
    ));
}

#[test]
fn completeness_retry_keeps_attempt_and_basis_rules() {
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let id = outcome_id("abc", "stream", 60, Basis::Allocated);
    assert_eq!(
        id,
        doc! {"usage_completeness_outcome_v1": format!("{digest}/stream/000000000000003c/Allocated")}
    );
    assert_eq!(
        retry_id("abc", "stream", 60),
        doc! {"usage_completeness_retry_v1": format!("{digest}/stream/000000000000003c")}
    );
    assert_eq!(
        retry_bounds("abc", "stream"),
        (
            doc! {"usage_completeness_retry_v1": format!("{digest}/stream/")},
            doc! {"usage_completeness_retry_v1": format!("{digest}/stream0")},
        )
    );
    let now = DateTime::from_millis(12_000);
    let retry = MinuteOutcome::Retry("projected_event_missing");
    let (outcome, action) = plan_outcome(&id, 60, Basis::Allocated, retry, None, now).unwrap();
    assert_eq!(
        outcome,
        doc! {
            "_id": &id, "document_schema_version": 1_i64, "status": "pending",
            "reason": "projected_event_missing", "attempts": 1_i64, "minute": 60_i64,
            "updated_at": now,
        }
    );
    assert!(matches!(action, RetryUpdate::Schedule(120)));
    for (previous, expected) in [
        (-9, 60),
        (-1, 60),
        (1, 240),
        (4, 1920),
        (5, 3600),
        (98, 3600),
    ] {
        let (_, action) =
            plan_outcome(&id, 60, Basis::Allocated, retry, Some(previous), now).unwrap();
        assert!(matches!(action, RetryUpdate::Schedule(delay) if delay == expected));
    }
    let (_, measured) = plan_outcome(&id, 60, Basis::Measured, retry, None, now).unwrap();
    assert!(matches!(measured, RetryUpdate::Leave));
    let (staged, clear) = plan_outcome(
        &id,
        60,
        Basis::Allocated,
        MinuteOutcome::Staged,
        Some(9),
        now,
    )
    .unwrap();
    assert_eq!(staged.get_str("status").unwrap(), "staged");
    assert_eq!(staged.get("reason"), Some(&Bson::Null));
    assert!(matches!(clear, RetryUpdate::Clear));
    let (held, clear) = plan_outcome(
        &id,
        60,
        Basis::Allocated,
        MinuteOutcome::Held("scope"),
        Some(9),
        now,
    )
    .unwrap();
    assert_eq!(held.get_str("status").unwrap(), "held");
    assert_eq!(held.get_str("reason").unwrap(), "scope");
    assert!(matches!(clear, RetryUpdate::Clear));
    assert!(matches!(
        plan_outcome(&id, 60, Basis::Allocated, retry, Some(i64::MAX), now),
        Err(EvidenceError::Corrupt)
    ));
    assert!(matches!(
        plan_outcome(&id, i64::MAX as u64 + 1, Basis::Allocated, retry, None, now),
        Err(EvidenceError::Corrupt)
    ));
}

#[test]
fn completeness_coverage_uses_exact_fact_and_resource() {
    let selected = json!({
        "bucket_start_ms": "60000", "fact_id": "fact", "evidence_revision": "9",
        "coverage": {"cpu": {"quality": "observed"}, "disk": {"quality": "observed"}},
        "quantities": {"sandbox_cpu_millis_seconds": "0", "sandbox_disk_used_byte_milliseconds_v1": "5"},
    });
    let event = json!({"facts": [
        {"bucket_start_ms": 60000},
        {"bucket_start_ms": "060000"},
        &selected,
        {"bucket_start_ms": "60000", "fact_id": "later"},
    ]});
    let fact = event_fact(&event, Number(60_000)).unwrap();
    assert_eq!(fact, &selected);
    assert_eq!(
        event_fact(&event, Number(60_001)),
        Err(EvidenceError::Corrupt)
    );
    let frozen = FrozenUsageEvent {
        event_id: "event".into(),
        stream_id: "stream".into(),
        digest: "digest".into(),
        namespace: "abc".into(),
        sequence: 4,
        produced_at_ms: 60_000,
        payload: vec![],
    };
    let reference = fact_reference(&frozen, fact).unwrap();
    assert_eq!(reference.fact_id, "fact");
    assert_eq!(reference.event_id, "event");
    assert_eq!(reference.event_digest, "digest");
    assert_eq!(reference.stream_id, "stream");
    assert_eq!(reference.evidence_revision, Number(9));
    assert_eq!(
        coverage(fact, Dimension::Cpu, Basis::Allocated),
        Ok(Coverage::ObservedZero)
    );
    assert_eq!(
        coverage(fact, Dimension::Disk, Basis::Measured),
        Ok(Coverage::Observed)
    );
    assert_eq!(
        coverage(fact, Dimension::Disk, Basis::Allocated),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(
        coverage(fact, Dimension::Memory, Basis::Measured),
        Err(EvidenceError::Corrupt)
    );
    let allocation = Allocation {
        running: true,
        cpu_millis: 100,
        memory_mib: 512,
        disk_gib: 8,
    };
    let mut capture = Captured {
        stream_id: "stream".into(),
        source: UsageEvent {
            sandbox_id: SandboxId("sbx_example".into()),
            owner: SubjectId("owner".into()),
            revision: 9,
            source_seq: 9,
            kind: UsageEventKind::Checkpoint,
            started_at: 60,
            ended_at: 120,
            allocation: allocation.clone(),
            next_allocation: allocation,
            status: "running".into(),
            quantity: Default::default(),
        },
        previous_revision: Some(8),
        source_gap: false,
        tracking_started_at: 60,
        complete_lifecycle: true,
        resource: ResourceSnapshot {
            runtime_id: Some("runtime".into()),
            runtime_generation: Some(7),
            home_id: Some("volume".into()),
            home_generation: Some("volume-generation".into()),
        },
    };
    assert_eq!(
        resource(&capture, Dimension::Memory),
        Some(Resource {
            id: "runtime".into(),
            generation: "7".into()
        })
    );
    assert_eq!(
        resource(&capture, Dimension::Disk),
        Some(Resource {
            id: "volume".into(),
            generation: "volume-generation".into()
        })
    );
    capture.source.allocation.running = false;
    assert_eq!(resource(&capture, Dimension::Cpu), None);
    capture.resource.home_generation = None;
    assert_eq!(resource(&capture, Dimension::Disk), None);
}
