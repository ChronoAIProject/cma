#![cfg(feature = "reporting")]

use std::collections::{BTreeMap, BTreeSet};

use cma_usage::{
    measured_index::{
        model::{self, Certification, Generation, Phase, Projection},
        sharded_capacity::{DayDirectory, Permit, PermitDirectory, SamplePartition, SHARDS},
        sharded_generation::{self as keys, ShardRoot, ShardedGeneration},
        CaptureError,
    },
    sandbox_metrics::measured_evidence::{CustodyProjection, RetainedObservation},
};
use mongodb::bson::{doc, Document};

#[test]
fn permit_directory_keeps_exact_slots_and_capacity() {
    let first = SamplePartition::for_sample("sample-robot-01");
    let repeated = SamplePartition::for_sample("sample-robot-01");
    assert_eq!(
        (first.preferred, first.fallback),
        (repeated.preferred, repeated.fallback)
    );
    assert!(first.preferred < SHARDS && first.fallback < SHARDS);

    let mut directory = PermitDirectory::default();
    let mut used = BTreeMap::new();
    for segment in 0..SHARDS {
        assert_eq!(
            directory.selected(segment, None).unwrap(),
            Some(Permit::Register(segment))
        );
        directory.register(segment).unwrap();
        used.insert(segment, 32);
    }
    assert!(matches!(directory.register(7), Err(CaptureError::Corrupt)));
    assert!(matches!(
        directory.selected(64, None),
        Err(CaptureError::Corrupt)
    ));
    assert_eq!(directory.alternative(33, &used).unwrap(), None);
    used.insert(32, 31);
    assert_eq!(
        directory.alternative(33, &used).unwrap(),
        Some(Permit::Spend {
            segment: 32,
            used: 31,
        })
    );
    used.remove(&7);
    assert!(matches!(
        directory.alternative(33, &used),
        Err(CaptureError::Corrupt)
    ));
    used.insert(7, 0);
    assert!(matches!(
        directory.verify_usage(&used),
        Err(CaptureError::Corrupt)
    ));
}

#[test]
fn day_directory_preserves_the_calendar_and_capacity() {
    let mut directory = DayDirectory::default();
    for day in 0..4096 {
        assert!(directory.register(day).unwrap());
    }
    assert!(!directory.register(7).unwrap());
    assert!(matches!(
        directory.register(4096),
        Err(CaptureError::Unavailable)
    ));
    let correct: BTreeSet<_> = (0..4096).collect();
    assert!(directory.verify_days(&correct).is_ok());
    let shifted: BTreeSet<_> = (1..4097).collect();
    assert!(matches!(
        directory.verify_days(&shifted),
        Err(CaptureError::Corrupt)
    ));
}

#[test]
fn generation_fields_and_complete_shard_membership_hold() {
    let digest = "a".repeat(64);
    assert!(matches!(
        ShardedGeneration::new(2, digest.clone(), None),
        Err(CaptureError::Corrupt)
    ));
    let mut generation = ShardedGeneration::new(2, digest.clone(), Some(digest.clone())).unwrap();
    generation.phase = Phase::Ready;
    generation.backfilled_rows = 77;
    generation.cursor = Some("original-row".into());
    generation.certification = Some(Certification {
        original_rows: 77,
        ordered_sha256: digest,
    });
    generation.validate().unwrap();

    let mut roots: Vec<_> = (0..SHARDS)
        .map(|slot| ShardRoot::new(2, slot).unwrap())
        .collect();
    roots[4].rows = 77;
    assert_eq!(
        generation
            .verify_shards(roots.clone(), false)
            .unwrap()
            .len(),
        64
    );
    assert!(matches!(
        generation.verify_shards(roots[..63].iter().cloned(), false),
        Err(CaptureError::Corrupt)
    ));
    let mut duplicate = roots.clone();
    duplicate[63] = roots[0].clone();
    assert!(matches!(
        generation.verify_shards(duplicate, false),
        Err(CaptureError::Corrupt)
    ));
    let mut short = roots.clone();
    short[4].rows = 76;
    assert!(matches!(
        generation.verify_shards(short, false),
        Err(CaptureError::Corrupt)
    ));
    roots[5].rows = u64::MAX;
    assert!(matches!(
        generation.verify_shards(roots, false),
        Err(CaptureError::Corrupt)
    ));
}

#[test]
fn stored_keys_and_numbers_are_exact() {
    assert_eq!(keys::shard_id(3, 17), "shard:3:17");
    assert_eq!(
        keys::series_id(3, 17, 24, "s:2"),
        "shard-series:3:17:24:s:2"
    );
    assert_eq!(keys::calendar_id(3), "shard-calendar:3");
    assert_eq!(keys::predecessor_id(3), "shard-predecessor:3");
    assert_eq!(
        keys::segment_id(3, 24, "s:2", 63),
        "permit-segment:3:24:s:2:63"
    );
    assert_eq!(
        model::canonical_number("18446744073709551615"),
        Some(u64::MAX)
    );
    for value in ["01", "+1", "-1", "18446744073709551616", "١"] {
        assert_eq!(model::canonical_number(value), None);
    }
    let mut root = ShardRoot::new(3, 17).unwrap();
    root.days.insert("1".into(), "a".repeat(64));
    assert!(root.validate(3).is_ok());
    assert!(matches!(root.validate(4), Err(CaptureError::Corrupt)));
    root.days.insert("01".into(), "a".repeat(64));
    assert!(matches!(root.validate(3), Err(CaptureError::Corrupt)));

    let mut legacy = Generation::new(3, "a".repeat(64)).unwrap();
    legacy.days.insert("1".into(), "a".repeat(64));
    assert!(legacy.validate().is_ok());
    legacy.days.insert("01".into(), "a".repeat(64));
    assert!(matches!(legacy.validate(), Err(CaptureError::Corrupt)));
}

#[test]
fn manifest_keeps_types_payload_and_predecessor() {
    let value = serde_json::json!({"x": 4});
    let good = model::sealed_versioned("manifest", 7, 2, &value).unwrap();
    let digest = good.get_str("payload_sha256").unwrap();
    let mut fields: Vec<_> = good.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    fields.reverse();
    let reordered: Document = fields.into_iter().collect();
    fn open(row: &Document, expected: Option<&str>) -> Result<serde_json::Value, CaptureError> {
        model::open_versioned(row, "manifest", 7, 2, expected)
    }
    assert_eq!(open(&reordered, Some(digest)).unwrap(), value);
    assert!(matches!(
        open(&good, Some("other")),
        Err(CaptureError::Corrupt)
    ));
    let mut extra = good.clone();
    extra.insert("unexpected", true);
    assert!(matches!(
        open(&extra, Some(digest)),
        Err(CaptureError::Corrupt)
    ));
    let mut narrower = good.clone();
    narrower.insert("generation", 7_i32);
    assert!(matches!(
        open(&narrower, Some(digest)),
        Err(CaptureError::Corrupt)
    ));
    let mut spaced = good;
    spaced.insert("payload", "{\"x\": 4}");
    assert!(matches!(open(&spaced, None), Err(CaptureError::Corrupt)));
}

#[test]
fn projection_keeps_the_retained_identity_and_bucket_boundaries() {
    let mut projection = Projection {
        generation: 3,
        source_row_id: "source".into(),
        kind: "sample".into(),
        keys: CustodyProjection {
            physical_series_id: "a".repeat(64),
            physical_sample_id: "b".repeat(64),
            timestamp_ms: 86_399_999,
            owner_id: "owner".into(),
            sandbox_id: "sandbox".into(),
            evidence_sha256: "c".repeat(64),
        },
        permit_segment: None,
    };
    assert_eq!(projection.id(), "3:source");
    assert_eq!((projection.hour(), projection.day()), (23, 0));
    assert_eq!(
        projection
            .document()
            .unwrap()
            .get_i64("schema_version")
            .unwrap(),
        1
    );
    projection.keys.timestamp_ms += 1;
    assert_eq!((projection.hour(), projection.day()), (24, 1));
    projection.permit_segment = Some(0);
    let current = projection.document().unwrap();
    assert_eq!(current.get_i64("schema_version").unwrap(), 2);
    assert_eq!(Projection::decode(&current).unwrap(), projection);
    projection.permit_segment = Some(64);
    assert!(matches!(
        Projection::decode(&projection.document().unwrap()),
        Err(CaptureError::Corrupt)
    ));
    projection.keys.owner_id.clear();
    assert!(matches!(projection.scope(), Err(CaptureError::Corrupt)));

    fn conflict_decoder(
        _: &Document,
        physical: &str,
        conflict: bool,
    ) -> Result<RetainedObservation, CaptureError> {
        assert_eq!(physical, "point");
        assert!(conflict);
        Err(CaptureError::Unavailable)
    }
    let row = doc! {"kind": "conflict", "physical_sample_id": "point"};
    assert!(matches!(
        Projection::from_source(3, &row, conflict_decoder),
        Err(CaptureError::Unavailable)
    ));
    let row = doc! {"kind": "unknown", "physical_sample_id": "point"};
    assert!(matches!(
        Projection::from_source(3, &row, conflict_decoder),
        Err(CaptureError::Corrupt)
    ));
}

#[test]
fn legacy_generation_preserves_inclusive_certificate_bound() {
    let mut root = Generation::new(1, "a".repeat(64)).unwrap();
    root.phase = Phase::Ready;
    root.rows = 17;
    root.certification = Some(Certification {
        original_rows: 16,
        ordered_sha256: "b".repeat(64),
    });
    assert!(root.validate().is_ok());
    root.certification.as_mut().unwrap().original_rows = 18;
    assert!(matches!(root.validate(), Err(CaptureError::Corrupt)));
    assert!(matches!(
        model::sealed("manifest", u64::MAX, &root),
        Err(CaptureError::Corrupt)
    ));
    let value = "x".repeat(8_388_606);
    assert!(model::sealed("manifest", 1, &value).is_ok());
    assert!(matches!(
        model::sealed("manifest", 1, &(value + "x")),
        Err(CaptureError::Unavailable)
    ));
}

#[test]
fn generation_decoder_and_manifest_authority_use_retained_inputs() {
    use cma_usage::measured_index_root_rules::{
        measured_index_legacy_root, measured_index_manifest_read, measured_index_manifest_write,
        measured_index_ready_generation,
        measured_index_root_error, measured_index_root_exists, measured_index_same_epoch,
        measured_index_select_generation, IndexedGenerationRead, IndexedManifestRead,
        IndexedManifestWrite, IndexedStoredRoot,
    };

    assert!(matches!(
        measured_index_select_generation(Some(i64::MAX), Some(2)),
        IndexedGenerationRead::Sharded(generation) if generation == i64::MAX as u64
    ));
    assert!(matches!(
        measured_index_select_generation(Some(0), Some(1)),
        IndexedGenerationRead::Legacy(0)
    ));
    for (generation, version) in [(Some(-1), Some(1)), (Some(3), Some(3)), (None, Some(2))] {
        assert!(matches!(
            measured_index_select_generation(generation, version),
            IndexedGenerationRead::Corrupt
        ));
    }
    assert!(measured_index_same_epoch(3, 3, "floor", "floor"));
    assert!(!measured_index_same_epoch(3, 4, "floor", "floor"));
    assert!(!measured_index_same_epoch(3, 3, "floor", "other"));
    assert_eq!(measured_index_ready_generation(3, true), Some(3));
    assert_eq!(measured_index_ready_generation(3, false), None);
    assert_eq!(
        measured_index_legacy_root(IndexedStoredRoot::<_, u64>::Legacy(3)),
        Some(3)
    );
    assert_eq!(
        measured_index_legacy_root(IndexedStoredRoot::<u64, _>::Sharded(3)),
        None
    );
    assert!(matches!(
        measured_index_manifest_write("manifest", 3, 2, Some("previous")),
        IndexedManifestWrite::Replace { id: "manifest", generation: 3, version: 2, previous: "previous" }
    ));
    assert!(matches!(
        measured_index_manifest_write("manifest", 3, 2, None),
        IndexedManifestWrite::Insert
    ));
    assert!(matches!(
        measured_index_manifest_read(Some(7u64), Some("digest")),
        IndexedManifestRead::Open { row: 7, digest: "digest" }
    ));
    assert!(matches!(
        measured_index_manifest_read::<u64>(None, None),
        IndexedManifestRead::Empty
    ));
    assert!(matches!(
        measured_index_manifest_read(Some(8u64), None),
        IndexedManifestRead::Corrupt
    ));
    assert!(matches!(
        measured_index_manifest_read::<u64>(None, Some("digest")),
        IndexedManifestRead::Corrupt
    ));
    assert!(measured_index_root_exists(Some(&3)));
    assert!(!measured_index_root_exists::<u64>(None));
    assert_eq!(
        measured_index_root_error(Some("retained"), "driver"),
        "retained"
    );
    assert_eq!(measured_index_root_error(None, "driver"), "driver");
}

#[test]
fn preview_boundaries_keep_cutoff_dispute_and_exact_quantity() {
    use cma_usage::{
        measured_preview_rules::{
            measured_preview_conflict, measured_preview_disputed, measured_preview_fetch,
            measured_preview_in_window, measured_preview_interval, measured_preview_retain,
            measured_preview_scan, measured_preview_select_series, measured_preview_status, measured_preview_window,
            PreviewInterval, RetainedSampleWrite,
        },
        sandbox_metrics::measured_evidence::{
            interval::{CpuSeconds, Quantity, Unresolved},
            EvidenceError,
        },
    };

    assert_eq!(measured_preview_window(17, 24), Some((17_000, 24_000)));
    assert_eq!(measured_preview_window(17, u64::MAX), None);
    assert_eq!(measured_preview_fetch(16_384), 16_385);
    assert_eq!(measured_preview_select_series(4, 7, 7, || -> Result<bool, ()> {
        panic!("the upper bound never compares series")
    }), Ok(false));
    assert_eq!(measured_preview_select_series(4, 7, 4, || Ok::<_, ()>(true)), Ok(true));
    assert_eq!(measured_preview_select_series(4, 7, 5, || Err(3u8)), Err(3u8));
    assert!(measured_preview_scan(5, 11, 5, 11));
    assert!(!measured_preview_scan(6, 11, 5, 11));
    assert!(!measured_preview_scan(5, 12, 5, 11));
    assert!(matches!(
        measured_preview_retain(false, Some(&7)),
        RetainedSampleWrite::ReplaceAndRefuse
    ));
    assert!(matches!(
        measured_preview_retain(true, Some(&7)),
        RetainedSampleWrite::AddConflict
    ));
    assert!(measured_preview_conflict(Err(
        EvidenceError::ConflictingObservation
    )));
    assert!(!measured_preview_conflict(Err(EvidenceError::Attribution)));
    assert!(!measured_preview_conflict(Ok(())));
    assert!(measured_preview_in_window(17, 24, 17));
    assert!(!measured_preview_in_window(17, 24, 24));
    assert!(!measured_preview_disputed::<u8>(&[]));
    assert!(measured_preview_disputed(&[7u8]));
    assert_eq!(measured_preview_status(0), "no_interval_coverage");
    assert_eq!(measured_preview_status(1), "preview");
    assert!(matches!(
        measured_preview_interval(Ok(Quantity::Cpu(CpuSeconds {
            significand: u128::MAX,
            exponent: -7,
        }))),
        PreviewInterval::Cpu {
            significand: u128::MAX,
            exponent: -7
        }
    ));
    assert!(matches!(
        measured_preview_interval(Ok(Quantity::ByteMilliseconds(9))),
        PreviewInterval::Bytes(9)
    ));
    assert!(matches!(
        measured_preview_interval(Err(Unresolved::CounterReset)),
        PreviewInterval::Unresolved("counter_reset")
    ));
}

#[test]
fn indexed_reader_preserves_bounds_and_original_query() {
    use cma_usage::measured_index_reader_rules::*;

    assert_eq!(measured_index_support_window(4, u64::MAX - 1, 19, 7), (0, 19));
    assert_eq!(measured_index_support_window(15, 30, 80, 7), (8, 37));
    assert!(measured_index_read_span(7, 27, 20));
    assert!(!measured_index_read_span(27, 7, 20));
    assert!(!measured_index_read_span(7, 28, 20));
    assert!(measured_index_inclusive_time(7, 27, 7));
    assert!(measured_index_inclusive_time(7, 27, 27));
    assert!(!measured_index_inclusive_time(7, 27, 28));
    assert_eq!(measured_index_bucket_probe(0, 2048), Some(1));
    assert_eq!(measured_index_bucket_probe(2048, 2048), Some(2049));
    assert_eq!(measured_index_bucket_probe(2049, 2048), None);

    let exact = measured_index_count_read(16_383, 1, 16_384);
    assert_eq!(exact.counted, Some(16_384));
    assert!(exact.within_limit);
    let over = measured_index_count_read(16_384, 1, 16_384);
    assert_eq!(over.counted, Some(16_385));
    assert!(!over.within_limit);
    let overflow = measured_index_count_read(usize::MAX, 1, usize::MAX);
    assert_eq!(overflow.counted, None);
    assert!(!overflow.within_limit);

    assert_eq!(measured_index_original_read(1, 3), IndexedOriginalRead::Corrupt);
    assert_eq!(measured_index_original_read(0, 0), IndexedOriginalRead::Empty);
    assert_eq!(measured_index_original_read(0, 3), IndexedOriginalRead::Read);
    assert!(measured_index_source_count(3, 3));
    assert!(!measured_index_source_count(3, 2));
    assert!(!measured_index_source_count(3, 4));
    assert_eq!(measured_index_parent_day(408), 17);
    assert_eq!(measured_index_parent_day(431), 17);
    assert_eq!(measured_index_parent_day(432), 18);
    assert_eq!(measured_index_anchor_read(true, false), IndexedAnchorRead::Retained);
    assert_eq!(measured_index_anchor_read(false, false), IndexedAnchorRead::ReadBucket);
    assert_eq!(measured_index_anchor_read(false, true), IndexedAnchorRead::Corrupt);
}

#[test]
fn indexed_reader_refuses_mismatched_custody_and_permit_usage() {
    use cma_usage::measured_index_reader_rules::*;

    assert!(measured_index_reconciled_source("source-1", "source-1", || true));
    assert!(!measured_index_reconciled_source("source-1", "source-1", || false));
    assert!(!measured_index_reconciled_source("source-1", "source-2", || {
        panic!("a mismatched source ID never compares BSON")
    }));

    assert!(measured_index_manifest_registration(4, 5, || None::<u8>));
    assert!(!measured_index_manifest_registration(4, 5, || Some(7u8)));
    assert!(!measured_index_manifest_registration(5, 5, || -> Option<u8> {
        panic!("a full manifest never changes shard membership")
    }));
    let point = |generation, hour, series: &'static str| IndexedBucketCoordinate {
        generation, hour, series,
    };
    assert_eq!(
        measured_index_verified_projection(point(3, 9, "series-a"), point(4, 9, "series-a"),
            || -> Result<bool, u8> { panic!("a different bucket never reads the leaf") },
            || -> Result<bool, u8> { panic!("a different bucket never checks the scope") }),
        Ok(false),
    );
    assert_eq!(
        measured_index_verified_projection(point(3, 9, "series-a"), point(3, 9, "series-a"),
            || Ok::<_, u8>(true), || Ok(false)),
        Ok(false),
    );
    assert!(measured_index_same_bucket(point(3, 9, "series-a"), point(3, 9, "series-a")));
    assert!(!measured_index_same_bucket(point(3, 9, "series-a"), point(4, 9, "series-a")));
    assert!(!measured_index_same_bucket(point(3, 9, "series-a"), point(3, 10, "series-a")));
    assert!(!measured_index_same_bucket(point(3, 9, "series-a"), point(3, 9, "series-b")));
    assert!(measured_index_same_leaf(Some("leaf-a"), "leaf-a"));
    assert!(!measured_index_same_leaf(Some("leaf-b"), "leaf-a"));
    assert!(!measured_index_same_leaf(None, "leaf-a"));
    assert!(measured_index_shard_identity(Some(3), 3));
    assert!(!measured_index_shard_identity(Some(3), 4));
    assert!(!measured_index_shard_identity(None, 3));

    assert_eq!(measured_index_legacy_scope(None, || Ok::<_, ()>(true)), Ok(true));
    assert_eq!(measured_index_legacy_scope(Some(7), || Ok::<_, ()>(true)), Ok(false));
    assert_eq!(measured_index_legacy_scope(None, || Ok::<_, ()>(false)), Ok(false));
    assert!(measured_index_sharded_scope(Some(7), Some(3), 3, true));
    assert!(!measured_index_sharded_scope(Some(7), Some(4), 3, true));
    assert!(!measured_index_sharded_scope(None, Some(3), 3, true));
    assert!(!measured_index_sharded_scope(Some(7), Some(3), 3, false));
    assert!(measured_index_hour_belongs(17, Some(408)));
    assert!(measured_index_hour_belongs(17, Some(431)));
    assert!(!measured_index_hour_belongs(17, Some(432)));
    assert!(!measured_index_hour_belongs(17, None));
    assert!(measured_index_discovery(2, None));
    assert!(!measured_index_discovery(0, None));
    assert!(!measured_index_discovery(2, Some("missing-series")));

    assert!(measured_index_first_occurrence::<u8>(None));
    assert!(!measured_index_first_occurrence(Some(&3u8)));

    assert!(measured_index_manifest_slot(2047, 2048));
    assert!(!measured_index_manifest_slot(2048, 2048));
    assert!(measured_index_manifest_set(None));
    assert!(!measured_index_manifest_set(Some("missing-digest")));
    assert_eq!(measured_index_required_permit(Some(3)), Ok(3));
    assert_eq!(measured_index_required_permit(None), Err(()));

    let rebuilt = [(3, 4), (7, 1)];
    assert!(measured_index_permit_usage(true, &rebuilt, &rebuilt));
    assert!(measured_index_permit_usage(false, &[], &[]));
    assert!(!measured_index_permit_usage(true, &[], &[]));
    assert!(!measured_index_permit_usage(false, &rebuilt, &rebuilt));
    assert!(!measured_index_permit_usage(true, &rebuilt, &[(3, 4), (7, 2)]));
    assert!(!measured_index_permit_usage(true, &rebuilt, &[(3, 4), (6, 1)]));
}

mod mongo {
    use cma_usage::measured_index::{
        model,
        reader::IndexedReader,
        root_store::{RootStore, TransactionError},
        sharded_capacity::{DayDirectory, SHARDS},
        sharded_generation::{self, ShardRoot, ShardedGeneration},
        CaptureError,
    };
    use mongodb::{bson::doc, Client};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn indexed_reader_queries_only_the_requested_shard_rows() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = Client::with_uri_str(&uri).await.unwrap();
        let database = client.database(&format!("indexed_shards_{}", uuid::Uuid::new_v4().simple()));
        let manifests = database.collection("manifests");
        let projections = database.collection("projections");
        let originals = database.collection("originals");
        let writer_floor = "a".repeat(64);
        let generation = ShardedGeneration::new(1, writer_floor.clone(), None).unwrap();
        let mut records = Vec::new();
        for shard in 0..SHARDS {
            let root = ShardRoot::new(generation.generation, shard).unwrap();
            records.push(
                model::sealed_versioned(
                    &sharded_generation::shard_id(generation.generation, shard),
                    generation.generation,
                    sharded_generation::VERSION,
                    &root,
                )
                .unwrap(),
            );
        }
        records.push(
            model::sealed_versioned(
                &sharded_generation::calendar_id(generation.generation),
                generation.generation,
                sharded_generation::VERSION,
                &DayDirectory::default(),
            )
            .unwrap(),
        );
        records.push(doc! {"_id": "unrelated", "payload": "invalid"});
        manifests.insert_many(records).await.unwrap();

        let reader = IndexedReader {
            roots: RootStore { manifests: &manifests, writer_floor: &writer_floor },
            projections: &projections,
            originals: &originals,
            decode: |_, _, _| unreachable!("the shard reader never decodes observations"),
            sample_id: str::to_owned,
        };
        let mut snapshot = client.start_session().snapshot(true).await.unwrap();
        let mut metadata = 0;
        let Ok(roots) = reader.read_shard_roots(&generation, &mut snapshot, &mut metadata).await else {
            panic!("the requested roots and calendar must be readable")
        };
        assert_eq!(roots.len(), usize::from(SHARDS));
        drop(snapshot);

        manifests
            .delete_one(doc! {"_id": sharded_generation::shard_id(generation.generation, 0)})
            .await
            .unwrap();
        let mut fresh = client.start_session().snapshot(true).await.unwrap();
        let mut fresh_metadata = 0;
        let missing = reader.read_shard_roots(&generation, &mut fresh, &mut fresh_metadata).await;
        assert!(matches!(missing, Err(TransactionError::Store(CaptureError::Corrupt))));
        database.drop().await.unwrap();
    }
}

#[test]
fn indexed_writer_preserves_refusals_and_write_order() {
    use cma_usage::measured_index_writer_rules::{
        measured_index_writer_admit_projection, measured_index_writer_reconcile_path,
    };
    assert_eq!(measured_index_writer_reconcile_path(None,
        || -> Result<bool, u8> { panic!("no hour means no scope read") },
        || -> Result<bool, u8> { panic!("no hour means no leaf read") }), Ok(false));
    assert_eq!(measured_index_writer_reconcile_path(Some("digest"),
        || Ok(true), || Err(5u8)), Err(5u8));
    assert_eq!(
        measured_index_writer_admit_projection(5, 5, || -> Result<Option<u8>, u8> {
            panic!("an over-limit projection never computes or inserts a leaf")
        }),
        Ok(false),
    );
    assert_eq!(measured_index_writer_admit_projection(4, 5, || Ok::<_, u8>(Some(1u8))), Ok(false));
    assert_eq!(measured_index_writer_admit_projection(4, 5, || Ok::<_, u8>(None::<u8>)), Ok(true));

    use cma_usage::measured_index_writer_rules::*;

    assert_eq!(measured_index_write_increment(0), Some(1));
    assert_eq!(measured_index_write_increment(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(measured_index_write_increment(u64::MAX), None);
    assert!(measured_index_replay_permit(None, None));
    assert!(measured_index_replay_permit(Some(3), Some(7)));
    assert!(!measured_index_replay_permit(Some(3), None));
    assert!(!measured_index_replay_permit(None, Some(7)));
    assert_eq!(measured_index_shard_write(3, 3, false), IndexedShardWrite::Use);
    assert_eq!(measured_index_shard_write(3, 3, true), IndexedShardWrite::Sealed);
    assert_eq!(measured_index_shard_write(3, 4, true), IndexedShardWrite::Corrupt);

    let directory = measured_index_permit_directory_write;
    assert_eq!(directory(true, None, None), PermitDirectoryWrite::Retain);
    assert_eq!(directory(false, None, None), PermitDirectoryWrite::ReadProjection);
    assert_eq!(directory(false, Some(true), None), PermitDirectoryWrite::Corrupt);
    assert_eq!(directory(false, Some(false), None), PermitDirectoryWrite::ReadSegments);
    assert_eq!(directory(false, Some(false), Some(true)), PermitDirectoryWrite::Corrupt);
    assert_eq!(directory(false, Some(false), Some(false)), PermitDirectoryWrite::Initialize);
    assert_eq!(
        measured_index_projection_write_order(),
        [
            IndexedProjectionWrite::SeriesManifest, IndexedProjectionWrite::HourDirectory,
            IndexedProjectionWrite::DayDirectory, IndexedProjectionWrite::ProjectionRow,
        ],
    );
    assert_eq!(
        measured_index_sharded_write_order(),
        [
            IndexedShardedEffect::RegisterDay, IndexedShardedEffect::ReservePermit,
            IndexedShardedEffect::InsertProjection, IndexedShardedEffect::PublishRoot,
        ],
    );
}


#[test]
fn measured_index_backfill_requires_a_confirmed_commit() {
    use cma_usage::measured_index_backfill_rules::{
        measured_index_backfill_committed, IndexedBackfillCommit,
    };

    let value = (17u64, true);
    assert_eq!(measured_index_backfill_committed(IndexedBackfillCommit::Committed, value), Some(value));
    assert_eq!(measured_index_backfill_committed(IndexedBackfillCommit::Retry, value), None);
    assert_eq!(measured_index_backfill_committed(IndexedBackfillCommit::Unknown, value), None);
    assert_eq!(measured_index_backfill_committed(IndexedBackfillCommit::Failed, value), None);
}

#[test]
fn measured_index_backfill_refuses_a_missing_or_wrong_predecessor() {
    use cma_usage::measured_index_backfill_rules::*;

    assert_eq!(
        measured_index_handoff(None, IndexedPredecessor::Missing),
        IndexedHandoff::StartFirst,
    );
    assert_eq!(
        measured_index_handoff(None, IndexedPredecessor::Legacy { ready: false }),
        IndexedHandoff::Noop,
    );
    assert_eq!(
        measured_index_handoff(Some("root-a"), IndexedPredecessor::Missing),
        IndexedHandoff::Unavailable,
    );
    assert_eq!(
        measured_index_handoff(Some("root-a"), IndexedPredecessor::Legacy { ready: false }),
        IndexedHandoff::Unavailable,
    );
    assert_eq!(
        measured_index_handoff(Some("root-a"), IndexedPredecessor::Legacy { ready: true }),
        IndexedHandoff::CheckLegacy,
    );
    assert_eq!(
        measured_index_handoff(
            Some("root-a"),
            IndexedPredecessor::Sharded { retained: Some("root-a") },
        ),
        IndexedHandoff::Noop,
    );
    assert_eq!(
        measured_index_handoff(
            Some("root-a"),
            IndexedPredecessor::Sharded { retained: Some("root-b") },
        ),
        IndexedHandoff::Unavailable,
    );
    assert!(measured_index_backfill_predecessor_input(None));
    assert!(measured_index_backfill_predecessor_input(Some(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )));
    assert!(!measured_index_backfill_predecessor_input(Some("invalid")));
    assert!(!measured_index_backfill_predecessor_input(Some(
        "Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )));
    assert_eq!(measured_index_backfill_epoch(None), Some(1));
    assert_eq!(measured_index_backfill_epoch(Some(14)), Some(15));
    assert_eq!(measured_index_backfill_epoch(Some(u64::MAX)), None);
    assert_eq!(measured_index_previous_epoch(14), Some(13));
    assert_eq!(measured_index_previous_epoch(0), None);
}

#[test]
fn measured_index_backfill_creates_shards_before_calendar_and_root() {
    use cma_usage::measured_index_backfill_rules::{
        measured_index_backfill_creation, IndexedBackfillCreation,
    };

    let mut expected: Vec<_> = (0..64).map(IndexedBackfillCreation::Shard).collect();
    expected.extend([IndexedBackfillCreation::Calendar, IndexedBackfillCreation::PublishFirst]);
    assert_eq!(measured_index_backfill_creation(64, false), expected);
    expected[65] = IndexedBackfillCreation::Handoff;
    assert_eq!(measured_index_backfill_creation(64, true), expected);
}

#[test]
fn measured_index_backfill_keeps_progress_and_certifies_exactly_one_projection_per_source() {
    use cma_usage::measured_index_backfill_rules::*;

    assert_eq!(measured_index_backfill_page(32, true, None), IndexedBackfillPage::Done(32));
    assert_eq!(measured_index_backfill_page(32, false, None), IndexedBackfillPage::ReadOriginals);
    assert_eq!(measured_index_backfill_page(32, false, Some(0)), IndexedBackfillPage::Done(32));
    assert_eq!(measured_index_backfill_page(32, false, Some(1)), IndexedBackfillPage::WritePage);
    assert!(measured_index_certified_count(false, 32, 32));
    assert!(!measured_index_certified_count(true, 32, 32));
    assert!(!measured_index_certified_count(false, 31, 32));
    assert!(!measured_index_certified_count(false, 33, 32));
    assert_eq!(measured_index_backfill_cursor(None), IndexedBackfillCursor::Start);
    assert_eq!(measured_index_backfill_cursor(Some("last row")), IndexedBackfillCursor::After("last row"));
    assert_eq!(measured_index_retained_certificate(true, Some(9)), IndexedRetainedCertificate::Retain(9));
    assert_eq!(measured_index_retained_certificate(false, Some(9)), IndexedRetainedCertificate::Build(Some(9)));
    assert_eq!(measured_index_retained_certificate::<u64>(true, None), IndexedRetainedCertificate::Corrupt);
}

#[test]
fn measured_index_certification_requires_the_exact_stream_and_predecessor() {
    use cma_usage::measured_index_backfill_rules::*;

    assert!(measured_index_certified_stream(false, 3, 3, "original", || "original".into()));
    assert!(!measured_index_certified_stream(false, 3, 3, "original", || "different".into()));
    assert!(!measured_index_certified_stream(true, 3, 3, "original", || {
        panic!("an extra projection prevents finalizing its digest");
    }));
    assert!(!measured_index_certified_stream(false, 2, 3, "original", || {
        panic!("an incorrect count prevents finalizing the digest");
    }));

    assert!(measured_index_certified_predecessor(4, 3, 3, 3, true, "floor", "floor"));
    assert!(!measured_index_certified_predecessor(4, 3, 3, 3, false, "floor", "floor"));
    assert!(!measured_index_certified_predecessor(4, 3, 2, 3, true, "floor", "floor"));
    assert!(!measured_index_certified_predecessor(4, 3, 3, 2, true, "floor", "floor"));
    assert!(!measured_index_certified_predecessor(4, 3, 3, 3, true, "floor", "other"));
    assert!(!measured_index_certified_predecessor(0, 3, u64::MAX, 3, true, "floor", "floor"));
    assert!(measured_index_certify_permitted_projection(Some(7), || true));
    assert!(!measured_index_certify_permitted_projection(Some(7), || false));
    assert!(!measured_index_certify_permitted_projection(None, || {
        panic!("an unadmitted projection is not compared");
    }));
}

#[test]
fn measured_index_certification_replaces_only_the_exact_checked_root() {
    use cma_usage::measured_index_backfill_rules::*;
    use cma_usage::measured_index_generation_rules::{IndexedCertificate, IndexedGenerationEvidence};

    let evidence = |cursor| IndexedGenerationEvidence {
        generation: 2, revision: 7, writer_floor: "floor", predecessor: Some("first"),
        cursor, backfilled: 3, ready: true,
        certification: Some(IndexedCertificate { rows: 3, digest: "stream" }),
    };
    let checked = evidence(Some("current"));
    let stale = evidence(Some("older"));
    assert!(!measured_index_same_certification_root(&checked, &stale, || {
        panic!("a stale root prevents directory comparison");
    }));
    let established = [("10", "day-zero"), ("11", "day-one")];
    assert!(measured_index_same_certification_root(&checked, &checked, || {
        measured_index_same_certification_directory(&established, &established)
    }));
    assert!(!measured_index_same_certification_root(&checked, &checked, || {
        measured_index_same_certification_directory(&established, &[("10", "day-zero")])
    }));
    assert!(!measured_index_same_certification_root(&checked, &checked, || {
        measured_index_same_certification_directory(&established, &[("10", "day-zero"), ("11", "old")])
    }));
}

#[test]
fn measured_index_certification_checks_scope_members_and_shard_totals() {
    use cma_usage::measured_index_backfill_rules::*;

    let directory = [("owner", ""), ("owner", "series")];
    assert!(measured_index_same_certification_scope(&directory, &directory));
    assert!(!measured_index_same_certification_scope(&[], &[]));
    assert!(!measured_index_same_certification_scope(&[("owner", "")], &directory));
    assert!(measured_index_nonempty_directory(1, 24));
    assert!(measured_index_nonempty_directory(24, 24));
    assert!(!measured_index_nonempty_directory(0, 24));
    assert!(!measured_index_nonempty_directory(25, 24));

    assert_eq!(measured_index_backfill_row_total(&[]), Some(0));
    assert_eq!(measured_index_backfill_row_total(&[3, 7, 11]), Some(21));
    assert_eq!(measured_index_backfill_row_total(&[u64::MAX, 1]), None);
    assert!(measured_index_certified_shard_rows(3, 3, &[(0, None), (3, Some(3))]));
    assert!(!measured_index_certified_shard_rows(3, 3, &[(0, Some(3)), (3, None)]));
    assert!(!measured_index_certified_shard_rows(4, 3, &[(0, None), (3, Some(3))]));
}

#[test]
fn measured_ledger_checks_exact_history_bytes_and_interval_coordinates() {
    use cma_usage::{
        measured_index::ledger::{checked_history_bytes, MAX_BATCH_PAYLOAD, MAX_HISTORY_BYTES},
        measured_ledger_rules::{measured_ledger_interval_bounds, measured_ledger_window_seconds},
    };

    assert_eq!(
        checked_history_bytes(MAX_BATCH_PAYLOAD, MAX_BATCH_PAYLOAD, MAX_HISTORY_BYTES).unwrap(),
        MAX_HISTORY_BYTES
    );
    assert!(matches!(
        checked_history_bytes(MAX_HISTORY_BYTES, 1, MAX_HISTORY_BYTES),
        Err(CaptureError::Unavailable)
    ));
    assert!(matches!(
        checked_history_bytes(usize::MAX, 1, usize::MAX),
        Err(CaptureError::Unavailable)
    ));
    assert_eq!(
        measured_ledger_interval_bounds(1999, 3001),
        Some((1999, 3001, 1, 3))
    );
    assert!(measured_ledger_interval_bounds(1, i64::MAX as u64 + 1).is_none());
    assert_eq!(
        measured_ledger_window_seconds(0, u64::MAX),
        (0, 18_446_744_073_709_551)
    );
}

#[test]
fn measured_ledger_retains_the_predecessor_and_checks_both_time_boundaries() {
    use cma_usage::measured_ledger_rules::{
        measured_ledger_event_predecessor, measured_ledger_event_reaches,
        measured_ledger_search_next, measured_ledger_search_probe, LedgerEventSearch,
    };

    let middle = measured_ledger_search_probe(2, 7).unwrap();
    assert_eq!(middle, 4);
    assert_eq!(
        measured_ledger_search_next(2, middle, 7, 10, 10_000),
        Some((5, 7))
    );
    assert_eq!(
        measured_ledger_search_next(2, middle, 7, 11, 10_000),
        Some((2, 4))
    );
    assert_eq!(
        measured_ledger_event_reaches(10, 10_000, LedgerEventSearch::ReachEnd),
        Some(true)
    );
    assert_eq!(
        measured_ledger_event_reaches(10, 10_001, LedgerEventSearch::ReachEnd),
        Some(false)
    );
    assert!(measured_ledger_event_predecessor(Some((1, 11)), 10_000));
    assert!(measured_ledger_event_predecessor(Some((3, 10)), 10_000));
    assert!(!measured_ledger_event_predecessor(Some((3, 11)), 10_000));
    assert!(!measured_ledger_event_predecessor(None, 10_000));
}

#[test]
fn measured_ledger_compares_the_whole_retained_request() {
    use cma_usage::measured_ledger_rules::{
        measured_ledger_request, CorrectionKey, LedgerRequest, LedgerScope,
    };

    let exact = LedgerRequest {
        scope: LedgerScope {
            owner: "owner",
            sandbox: "sandbox",
            window: "window",
            from_ms: 1_000,
            to_ms: 2_000,
            rate_card: "rate",
            rate_card_version: 4,
        },
        cutoff_ms: 3_000,
        correction: Some(CorrectionKey {
            evidence_id: "prior",
            digest: "prior-digest",
        }),
    };
    let mut candidate = LedgerRequest {
        scope: LedgerScope {
            owner: "owner",
            sandbox: "sandbox",
            window: "window",
            from_ms: 1_000,
            to_ms: 2_000,
            rate_card: "rate",
            rate_card_version: 4,
        },
        cutoff_ms: 3_000,
        correction: exact.correction,
    };
    assert!(measured_ledger_request(&exact, &candidate));
    candidate.correction = Some(CorrectionKey {
        evidence_id: "prior",
        digest: "other-digest",
    });
    assert!(!measured_ledger_request(&exact, &candidate));
    candidate.correction = exact.correction;
    candidate.scope.rate_card_version += 1;
    assert!(!measured_ledger_request(&exact, &candidate));
}
