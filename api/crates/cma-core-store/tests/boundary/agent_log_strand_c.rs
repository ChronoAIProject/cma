use cma_core_store::{
    agent_log_reader_rules::{
        authorized_end, containing_seal, creation_lineage, needs_active_proof,
        old_agent_for_sidecars, permits_compatibility_page, permits_segment_range, requested_row,
        seal_neighbors, sealed_prefix, shorter_point_window, sidecar_field, SealNeighbors,
    },
    agent_log_segments::{HEADS, PROJECTIONS},
    agent_log_storage::require_complete_audit_batch,
};
use mongodb::bson::{doc, Bson};

#[test]
fn agent_log_codec_preserves_widths_identity_and_digest_inputs() {
    use cma_core_store::agent_log_segments::{
        codec_rules::{framed_digest_bytes, seal_encoded_size_fits, seal_predecessor_matches},
        digest, require_agent_version, Seal,
    };
    use mongodb::bson::{self, spec::BinarySubtype, Binary};

    for version in [Bson::Int32(1), Bson::Int64(2)] {
        assert_eq!(
            require_agent_version(&doc! {"document_schema_version": version}),
            Ok(())
        );
    }
    for version in [Bson::Int32(-1), Bson::Int64(3), Bson::Double(1.0)] {
        assert_eq!(
            require_agent_version(&doc! {"document_schema_version": version}),
            Err("unsupported Agent document schema version".into())
        );
    }
    assert_eq!(
        require_agent_version(&doc! {}),
        Err("unsupported Agent document schema version".into())
    );

    let original = digest::binary([5u8, 7, 9]);
    assert_eq!(original.subtype, BinarySubtype::Generic);
    assert_eq!(framed_digest_bytes(&original.bytes), (3, &[5u8, 7, 9][..]));
    let wrong_type = Binary {
        subtype: BinarySubtype::UserDefined(0x80),
        bytes: original.bytes.clone(),
    };
    assert!(seal_predecessor_matches(
        Some(&original),
        &original,
        Binary::eq
    ));
    assert!(!seal_predecessor_matches(
        Some(&wrong_type),
        &original,
        Binary::eq
    ));
    assert!(!seal_predecessor_matches(None, &original, Binary::eq));
    assert!(seal_encoded_size_fits(1_048_575));
    assert!(!seal_encoded_size_fits(1_048_576));

    let incarnation = "a".repeat(64);
    let mut previous = Seal {
        id: Seal::identity("agt_fixture", &incarnation, 0),
        format_version: 1,
        agent_id: "agt_fixture".into(),
        incarnation,
        ordinal: 0,
        start_seq: 1,
        end_seq: 1,
        entry_count: 1,
        encoded_bytes: 12,
        previous_seal: None,
        prefix_count: 1,
        prefix_bytes: 12,
        leaf_digests: digest::binary([0x12; 32]),
        seal_digest: digest::binary([]),
        digest_version: digest::VERSION.into(),
        sealing_operation: "seal-first".into(),
        source_format: "legacy_v1".into(),
        storage_kind: "mongo".into(),
    };
    previous.seal_digest = previous.digest();
    let sealed = bson::serialize_to_document(&previous).unwrap();
    assert_eq!(Seal::read(sealed.clone()).unwrap(), previous);
    let mut wrong_width = sealed;
    wrong_width.insert("ordinal", 0_i32);
    assert!(Seal::read(wrong_width).is_err());

    let mut successor = previous.clone();
    successor.ordinal = 1;
    successor.start_seq = 2;
    successor.end_seq = 2;
    successor.prefix_count = 2;
    successor.prefix_bytes = 24;
    successor.previous_seal = Some(previous.seal_digest.clone());
    assert!(successor.follows(&previous).is_ok());
    successor.previous_seal.as_mut().unwrap().subtype = BinarySubtype::UserDefined(0x80);
    assert!(successor.follows(&previous).is_err());
}

#[test]
fn snapshot_requires_exact_server_time_and_one_closed_row() {
    use cma_core_store::agent_log_segments::snapshot::rules::{
        snapshot_cursor, snapshot_find, snapshot_row,
    };

    let projection = doc! {"preview_size": 1_i32};
    let request = snapshot_find("agents", "agent-a", Some(&projection));
    assert_eq!(request.collection, "agents");
    assert_eq!(request.identity, ("_id", "agent-a"));
    assert_eq!(request.limit, 1_i64);
    assert!(request.single_batch);
    assert_eq!(request.projection, Some(("projection", &projection)));
    assert!(
        snapshot_find::<&mongodb::bson::Document>("agents", "agent-a", None)
            .projection
            .is_none()
    );

    assert!(snapshot_cursor(Some((7, 12)), (7, 12), Some(0)));
    assert!(!snapshot_cursor(Some((7, 11)), (7, 12), Some(0)));
    assert!(!snapshot_cursor(Some((6, 12)), (7, 12), Some(0)));
    assert!(!snapshot_cursor(Some((7, 12)), (7, 12), Some(1)));
    assert!(!snapshot_cursor(None, (7, 12), Some(0)));
    assert!(!snapshot_cursor(Some((7, 12)), (7, 12), None));

    let row = doc! {"_id": "agent-a"};
    assert!(std::ptr::eq(
        snapshot_row(std::slice::from_ref(&row)).unwrap(),
        &row
    ));
    assert!(snapshot_row::<mongodb::bson::Document>(&[]).is_none());
    assert!(snapshot_row(&[row, doc! {"_id": "agent-b"}]).is_none());
}

#[test]
fn source_key_routes_keep_cache_and_probe_precedence() {
    use cma_core_store::agent_log_segments::source_keys::rules::{
        source_index_plan, source_index_ready, source_index_refresh, source_outside,
        source_probe_charge, source_range_plan, OutsideSourceRange, SourceIndexPlan,
        SourceProbeCharge, SourceRangePlan,
    };

    assert!(source_index_ready(0));
    assert!(!source_index_ready(1));
    assert!(matches!(
        source_index_plan::<u8>(None),
        SourceIndexPlan::Inspect
    ));
    assert!(matches!(
        source_index_plan(Some((7, false))),
        SourceIndexPlan::Qualify(7)
    ));
    assert_eq!(
        source_index_refresh(source_index_plan(Some((9, true))), true),
        Some(9)
    );
    assert_eq!(
        source_index_refresh(source_index_plan(Some((7, false))), true),
        None
    );
    assert_eq!(
        source_index_refresh(source_index_plan(Some((9, true))), false),
        None
    );
    let row = doc! {"seq": 6_i64};
    assert!(matches!(
        source_probe_charge(Some(&row)),
        SourceProbeCharge::Document(observed) if std::ptr::eq(observed, &row)
    ));
    assert!(matches!(
        source_probe_charge::<&mongodb::bson::Document>(None),
        SourceProbeCharge::Empty(5)
    ));
    for prefetched in [None, Some(false), Some(true)] {
        assert!(matches!(
            source_range_plan(true, prefetched),
            SourceRangePlan::Malformed
        ));
    }
    assert!(matches!(
        source_range_plan(false, Some(false)),
        SourceRangePlan::Prefetched(false)
    ));
    assert!(matches!(
        source_range_plan(false, Some(true)),
        SourceRangePlan::Prefetched(true)
    ));
    assert!(matches!(
        source_range_plan(false, None),
        SourceRangePlan::ReadOutside
    ));
    assert!(source_outside(false).is_ok());
    assert!(matches!(source_outside(true), Err(OutsideSourceRange)));
}

#[test]
fn compatibility_and_retry_windows_respect_both_bounds() {
    assert!(!permits_compatibility_page(0));
    assert!(permits_compatibility_page(1));
    assert!(permits_compatibility_page(200));
    assert!(!permits_compatibility_page(201));
    assert_eq!(authorized_end(20, 10, 200), 10);
    assert_eq!(authorized_end(20, 21, 200), 21);
    assert_eq!(authorized_end(u64::MAX - 1, u64::MAX, 200), u64::MAX);
    assert_eq!(
        shorter_point_window(u64::MAX - 3, u64::MAX),
        Some(u64::MAX - 2)
    );
    assert_eq!(shorter_point_window(20, 21), None);
    assert_eq!(shorter_point_window(20, 19), None);
    assert!(sealed_prefix(9, 10, 11));
    assert!(!sealed_prefix(9, 11, 11));
    assert!(!sealed_prefix(10, 10, 11));
    assert!(permits_segment_range(7, 7, 7, 7));
    assert!(!permits_segment_range(8, 7, 8, 8));
    assert!(!permits_segment_range(7, 8, 7, 8));
    assert!(!permits_segment_range(7, 8, 8, 7));
    assert!(needs_active_proof(true, 9, 9, 11));
    assert!(needs_active_proof(true, 9, 11, 11));
    assert!(!needs_active_proof(true, 9, 10, 11));
    assert!(!needs_active_proof(false, 9, 11, 11));
    assert!(!requested_row(9, 10, 9));
    assert!(requested_row(9, 10, 10));
    assert!(!requested_row(9, 10, 11));
}

#[test]
fn sealed_rows_require_the_captured_range_and_lineage() {
    assert!(creation_lineage(1, "ws", "wt", "ws", "wt"));
    assert!(!creation_lineage(1, "other", "wt", "ws", "wt"));
    assert!(!creation_lineage(1, "ws", "other", "ws", "wt"));
    assert!(!creation_lineage(2, "ws", "wt", "ws", "wt"));
    for seq in [8, 10] {
        assert!(containing_seal(true, 8, 10, 1, 2, seq));
        assert!(!containing_seal(false, 8, 10, 1, 2, seq));
        assert!(!containing_seal(true, 8, 10, 2, 2, seq));
    }
    assert!(!containing_seal(true, 8, 10, 1, 2, 7));
    assert!(!containing_seal(true, 8, 10, 1, 2, 11));
    assert_eq!(
        seal_neighbors(0, 1),
        SealNeighbors {
            previous: None,
            next_seal: None
        }
    );
    assert_eq!(
        seal_neighbors(1, 3),
        SealNeighbors {
            previous: Some(0),
            next_seal: Some(2)
        }
    );
    assert_eq!(
        seal_neighbors(i64::MAX - 1, i64::MAX),
        SealNeighbors {
            previous: Some(i64::MAX - 2),
            next_seal: None
        }
    );
}

#[test]
fn sidecar_retention_probes_only_per_agent_collections() {
    const POLICY: &str = "agent_log_gates";
    assert_eq!(
        old_agent_for_sidecars(true, false, Some("agent")),
        Some("agent")
    );
    assert_eq!(old_agent_for_sidecars(true, false, None), None);
    assert_eq!(old_agent_for_sidecars(false, false, Some("agent")), None);
    assert_eq!(old_agent_for_sidecars(true, true, Some("agent")), None);
    assert_eq!(
        sidecar_field(HEADS, POLICY, HEADS, PROJECTIONS),
        Some("_id")
    );
    assert_eq!(
        sidecar_field(PROJECTIONS, POLICY, HEADS, PROJECTIONS),
        Some("_id")
    );
    assert_eq!(
        sidecar_field("other", POLICY, HEADS, PROJECTIONS),
        Some("agent_id")
    );
    assert_eq!(sidecar_field(POLICY, POLICY, HEADS, PROJECTIONS), None);
}

#[test]
fn audit_receipts_require_all_writes_and_clean_status() {
    assert!(require_complete_audit_batch(&doc! { "n": 2 }, 2).is_ok());
    assert!(require_complete_audit_batch(&doc! { "n": 2_i64, "writeErrors": [] }, 2).is_ok());
    for receipt in [
        doc! {},
        doc! { "n": "2" },
        doc! { "n": 1 },
        doc! { "n": 3 },
        doc! { "n": 2, "writeErrors": Bson::Null },
        doc! { "n": 2, "writeErrors": [{ "code": 1 }] },
        doc! { "n": 2, "writeConcernError": Bson::Null },
    ] {
        assert!(require_complete_audit_batch(&receipt, 2).is_err());
    }
}

#[test]
fn segment_scan_admission_and_source_evidence() {
    use cma_core_store::agent_log_reader_rules::{
        charge_segment_row, permits_segment_scan, source_row, SourceRow,
    };
    assert!(permits_segment_scan(1, 10_128, 10_128));
    assert!(!permits_segment_scan(1, 10_129, 10_128));
    assert!(!permits_segment_scan(2, 1, 10_128));
    assert_eq!(source_row(true, Some(1), 1, 2, true), SourceRow::Accepted);
    assert_eq!(
        source_row(true, Some(1), 1, 2, false),
        SourceRow::InvalidCreation
    );
    assert_eq!(
        source_row(true, Some(2), 2, 2, true),
        SourceRow::InvalidCreation
    );
    assert_eq!(
        source_row(false, Some(2), 2, 2, true),
        SourceRow::SequenceConflict
    );
    assert_eq!(
        source_row(true, None, 2, 2, false),
        SourceRow::SequenceConflict
    );
    assert_eq!(
        source_row(true, Some(3), 3, 2, false),
        SourceRow::SequenceConflict
    );
    assert_eq!(
        charge_segment_row(1, 16_777_216, 16_777_217),
        Some(16_777_217)
    );
    assert_eq!(charge_segment_row(0, 16_777_217, i64::MAX), None);
    assert_eq!(charge_segment_row(8, 3, 10), None);
    assert_eq!(charge_segment_row(i64::MAX, 1, i64::MAX), None);
}

#[test]
fn legacy_integrity_prefix_matches_captured_revision_and_shape() {
    use cma_core_store::agent_log_reader_rules::{
        legacy_prefix_shape, legacy_prefix_state, LegacyPrefixEvidence, LegacyPrefixState,
    };
    assert_eq!(
        legacy_prefix_state(10, 20, 10, 20),
        LegacyPrefixState::Current
    );
    assert_eq!(
        legacy_prefix_state(10, 19, 10, 20),
        LegacyPrefixState::Stale
    );
    assert_eq!(legacy_prefix_state(9, 21, 10, 20), LegacyPrefixState::Ahead);
    assert_eq!(
        legacy_prefix_state(11, 19, 10, 20),
        LegacyPrefixState::Ahead
    );
    let prefix = || LegacyPrefixEvidence {
        head: 2,
        entries: 2,
        bytes: 100,
        through: 2,
        history_matches: true,
        zero_head_hash: false,
    };
    assert!(legacy_prefix_shape(prefix(), 2, 100));
    assert!(!legacy_prefix_shape(prefix(), 1, 100));
    assert!(!legacy_prefix_shape(prefix(), 2, 99));
    assert!(!legacy_prefix_shape(
        LegacyPrefixEvidence {
            entries: 1,
            ..prefix()
        },
        2,
        100
    ));
    assert!(!legacy_prefix_shape(
        LegacyPrefixEvidence {
            through: 1,
            ..prefix()
        },
        2,
        100
    ));
    assert!(!legacy_prefix_shape(
        LegacyPrefixEvidence {
            history_matches: false,
            ..prefix()
        },
        2,
        100
    ));
    assert!(!legacy_prefix_shape(
        LegacyPrefixEvidence {
            head: 0,
            entries: 0,
            bytes: 0,
            through: 0,
            history_matches: true,
            zero_head_hash: false,
        },
        2,
        100
    ));
}

#[test]
fn retained_turn_requires_its_original_start() {
    use cma_core_store::agent_log_reader_rules::{retained_turn_in_range, retained_turn_start};
    assert!(retained_turn_in_range(8, 8));
    assert!(!retained_turn_in_range(0, 8));
    assert!(!retained_turn_in_range(9, 8));
    assert!(retained_turn_start(8, true, 8, Some(8)));
    assert!(!retained_turn_start(8, false, 8, Some(8)));
    assert!(!retained_turn_start(8, true, 7, Some(8)));
    assert!(!retained_turn_start(8, true, 8, None));
    assert!(!retained_turn_start(8, true, 8, Some(7)));
}

#[test]
fn point_and_preview_reads_enforce_authority_and_capacity() {
    use cma_core_store::agent_log_reader_rules::{
        bounded_read_bytes, captured_point_matches, permits_preview_read, point_proof_source,
        preview_payload_capacity, preview_size_matches, PointProofSource,
    };
    assert_eq!(bounded_read_bytes(3, 5, 8), Some(8));
    assert_eq!(bounded_read_bytes(3, 5, 7), None);
    assert_eq!(bounded_read_bytes(usize::MAX, 1, usize::MAX), None);
    assert!(captured_point_matches(true, 9, Some(9)));
    assert!(!captured_point_matches(false, 9, Some(9)));
    assert!(!captured_point_matches(true, 9, None));
    assert_eq!(
        point_proof_source(8, 8, Some((4, 8))),
        PointProofSource::Active
    );
    assert_eq!(
        point_proof_source(7, 8, Some((4, 7))),
        PointProofSource::CachedSeal
    );
    assert_eq!(
        point_proof_source(6, 8, Some((4, 5))),
        PointProofSource::ReadSeal
    );
    assert!(permits_preview_read(false, 128));
    assert!(!permits_preview_read(false, 127));
    assert!(!permits_preview_read(true, 1024));
    assert_eq!(preview_payload_capacity(127), 0);
    assert_eq!(preview_payload_capacity(128), 0);
    assert_eq!(preview_payload_capacity(129), 1);
    assert!(preview_size_matches(321, 321));
    assert!(!preview_size_matches(320, 321));
}

#[test]
fn captured_head_and_legacy_scan_retain_exact_bounds() {
    use cma_core_store::agent_log_reader_rules::{
        active_tail_fits, captured_head_matches, legacy_scan_limit, next_legacy_row,
    };
    assert!(captured_head_matches(true, true, 5, Some(77), 5, 77));
    assert!(!captured_head_matches(false, true, 5, Some(77), 5, 77));
    assert!(!captured_head_matches(true, false, 5, Some(77), 5, 77));
    assert!(!captured_head_matches(true, true, 4, Some(77), 5, 77));
    assert!(!captured_head_matches(true, true, 5, None, 5, 77));
    assert!(!captured_head_matches(true, true, 5, Some(76), 5, 77));
    assert!(active_tail_fits(7, 100, None));
    assert!(active_tail_fits(7, 100, Some((7, 100))));
    assert!(!active_tail_fits(8, 100, Some((7, 100))));
    assert!(!active_tail_fits(7, 101, Some((7, 100))));
    assert_eq!(legacy_scan_limit(0), 1);
    assert_eq!(legacy_scan_limit(10_128), 10_129);
    assert_eq!(legacy_scan_limit(i64::MAX as u64 - 1), i64::MAX);
    assert_eq!(legacy_scan_limit(u64::MAX), i64::MAX);
    assert!(next_legacy_row(3, 4, 4));
    assert!(!next_legacy_row(3, 5, 5));
    assert!(!next_legacy_row(3, 4, 3));
    assert!(!next_legacy_row(u64::MAX, 0, u64::MAX));
}

#[test]
fn legacy_integrity_record_preserves_wire_and_refusals() {
    use cma_core_store::agent_log_storage::{parse_integrity, LogIntegrity, INTEGRITY_FIELD};
    use layer2_core::sandbox::{store::SandboxStoreError, AgentLogCheckpoint};
    use mongodb::bson::{serialize_to_document, spec::BinarySubtype, Binary};

    let generic = |byte| Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![byte; 32],
    };
    let checkpoint = AgentLogCheckpoint::empty();
    let record = LogIntegrity {
        head_seq: 0,
        entry_count: 0,
        encoded_bytes: 0,
        head_hash: [0; 32],
        bound_agent_revision: 17,
        history_identity: [7; 32],
        semantic: checkpoint.clone(),
    };
    let block = record.to_document().unwrap();
    assert_eq!(
        block,
        doc! {
            "format": 1_i64,
            "head_seq": 0_i64,
            "head_hash": generic(0),
            "entry_count": 0_i64,
            "encoded_bytes": 0_i64,
            "bound_agent_revision": 17_i64,
            "history_identity": generic(7),
            "semantic_checkpoint_v1": serialize_to_document(&checkpoint).unwrap(),
        }
    );
    let root = |value| doc! { (INTEGRITY_FIELD): value };
    assert_eq!(parse_integrity(&root(block.clone())).unwrap(), Some(record));
    assert!(parse_integrity(&doc! {}).unwrap().is_none());
    assert!(parse_integrity(&root(doc! { "format": 2_i64 }))
        .unwrap()
        .is_none());
    assert!(matches!(parse_integrity(&root(doc! { "format": 1 })),
        Err(SandboxStoreError::Corrupt(message)) if message.starts_with("format: ")));
    let mut invalid = block.clone();
    invalid.insert("head_seq", -1_i64);
    invalid.insert("head_hash", Bson::Null);
    assert_eq!(
        parse_integrity(&root(invalid)),
        Err(SandboxStoreError::Corrupt(
            "agent log integrity head sequence must not be negative".into(),
        ))
    );
    let mut malformed_hash = block.clone();
    malformed_hash.insert(
        "history_identity",
        Binary {
            subtype: BinarySubtype::Uuid,
            ..generic(7)
        },
    );
    assert_eq!(
        parse_integrity(&root(malformed_hash)),
        Err(SandboxStoreError::Corrupt(
            "integrity field history_identity has invalid length".into(),
        ))
    );
    let mut without_hash = block.clone();
    without_hash.remove("head_hash");
    assert_eq!(
        parse_integrity(&root(without_hash.clone())),
        Err(SandboxStoreError::Corrupt(
            "missing integrity field head_hash".into(),
        ))
    );
    without_hash.insert("head_hash", Bson::Null);
    assert_eq!(
        parse_integrity(&root(without_hash)),
        Err(SandboxStoreError::Corrupt(
            "integrity field head_hash is not binary".into(),
        ))
    );
    let mut unsupported_checkpoint = block;
    unsupported_checkpoint
        .get_document_mut("semantic_checkpoint_v1")
        .unwrap()
        .insert("format", 2);
    assert_eq!(
        parse_integrity(&root(unsupported_checkpoint)),
        Err(SandboxStoreError::Corrupt(
            "unsupported semantic checkpoint format".into(),
        ))
    );
}

#[test]
fn legacy_integrity_carry_and_append_preserve_exact_limits() {
    use cma_core_store::agent_log_reader_rules::{
        legacy_append_fits, permits_legacy_integrity_carry,
    };
    let proof = (9, 77, 77);
    assert!(permits_legacy_integrity_carry(proof, (9, 77), true, true));
    assert!(!permits_legacy_integrity_carry(proof, (10, 77), true, true));
    assert!(!permits_legacy_integrity_carry(proof, (9, 76), true, true));
    assert!(!permits_legacy_integrity_carry(proof, (9, 77), true, false));
    assert!(!permits_legacy_integrity_carry(proof, (9, 77), false, true));
    assert!(!permits_legacy_integrity_carry(
        (9, 77, 76),
        (9, 77),
        true,
        true
    ));
    assert!(legacy_append_fits((8, 70), (2, 30), (10, 100)));
    assert!(!legacy_append_fits((8, 70), (3, 30), (10, 100)));
    assert!(!legacy_append_fits((8, 70), (2, 31), (10, 100)));
    assert!(!legacy_append_fits(
        (u64::MAX, 0),
        (1, 0),
        (u64::MAX, usize::MAX)
    ));
    assert!(!legacy_append_fits(
        (0, usize::MAX),
        (0, 1),
        (u64::MAX, usize::MAX)
    ));
}

#[test]
fn legacy_integrity_queries_keep_the_original_bounds() {
    use cma_core_store::agent_log_storage::legacy_after_head_filter;

    assert_eq!(
        legacy_after_head_filter("agt_a", None),
        doc! { "agent_id": "agt_a" }
    );
    assert_eq!(
        legacy_after_head_filter("agt_a", Some(77)),
        doc! { "agent_id": "agt_a", "seq": { "$gt": 77_i64 } },
    );
}

#[test]
fn legacy_integrity_accepts_only_the_tail_and_single_quarantine_match() {
    use cma_core_store::agent_log_reader_rules::{legacy_quarantine_matched, legacy_tail_matches};

    assert!(legacy_tail_matches(true, 77, 77, false));
    assert!(!legacy_tail_matches(true, 76, 77, false));
    assert!(!legacy_tail_matches(false, 77, 77, false));
    assert!(!legacy_tail_matches(true, 77, 77, true));
    assert!(legacy_quarantine_matched(1));
    assert!(!legacy_quarantine_matched(0));
    assert!(!legacy_quarantine_matched(2));
}

#[test]
fn legacy_append_sequences_count_after_the_captured_head() {
    use cma_core_store::agent_log_reader_rules::legacy_append_sequence;

    assert_eq!(legacy_append_sequence(0, 0), Some(1));
    assert_eq!(legacy_append_sequence(40, 2), Some(43));
    assert_eq!(legacy_append_sequence(u64::MAX - 2, 1), Some(u64::MAX));
    assert_eq!(legacy_append_sequence(u64::MAX - 2, 2), None);
    assert_eq!(legacy_append_sequence(2, u64::MAX), None);
}

#[test]
fn dormant_progress_preserves_bson_fields_and_refusals() {
    use cma_core_store::agent_log_storage::inactivity::{
        decode_progress, encode_progress, invalid, Preparation, Progress,
    };
    use cma_core_store::agent_log_storage::QUARANTINE_FIELD;

    let progress = Progress {
        revision: 17,
        head: 3,
        lineage: [7; 32],
        through: 0,
        bytes: 0,
        tail_hash: [0; 32],
        state: Preparation::Pending,
        integrity: None,
    };
    let encoded = encode_progress(&progress).unwrap();
    assert_eq!(
        encoded,
        doc! {
            "revision": 17_i64, "head": 3_i64, "lineage": vec![7_i32; 32],
            "through": 0_i64, "bytes": 0_i64, "tail_hash": vec![0_i32; 32],
            "state": "pending", "integrity": Bson::Null,
        },
    );
    let decoded = decode_progress(&doc! {"inactivity_log_proof_v1": encoded.clone()})
        .unwrap()
        .unwrap();
    assert_eq!(decoded.revision, 17);
    assert_eq!(decoded.head, 3);
    assert_eq!(decoded.lineage, [7; 32]);
    assert!(decoded.state == Preparation::Pending);
    assert!(decode_progress(&doc! {}).unwrap().is_none());
    assert_eq!(
        decode_progress(&doc! { (QUARANTINE_FIELD): Bson::Null }).err(),
        Some(invalid()),
    );
    let mut unexpected_field = encoded;
    unexpected_field.insert("future", 1);
    assert_eq!(
        decode_progress(&doc! {"inactivity_log_proof_v1": unexpected_field}).err(),
        Some(invalid()),
    );
}

#[test]
fn dormant_progress_requires_an_exact_bounded_prefix() {
    use cma_core_store::agent_log_reader_rules::{
        inactivity_position_current, inactivity_progress_valid, InactivityProgressShape,
    };

    let mut p = InactivityProgressShape {
        revision: 8,
        head: 12,
        through: 12,
        bytes: 90,
        lineage_matches: true,
        zero_tail: false,
        certified: true,
    };
    let current = (8, 12);
    let limits = (15, 90);
    assert!(inactivity_progress_valid(&p, current, limits));
    assert!(!inactivity_progress_valid(&p, current, (15, 89)));
    assert!(!inactivity_progress_valid(&p, current, (11, 90)));
    p.through = 11;
    assert!(!inactivity_progress_valid(&p, current, limits));
    p.certified = false;
    assert!(inactivity_progress_valid(&p, current, limits));
    p.through = 0;
    assert!(!inactivity_progress_valid(&p, current, limits));
    p.bytes = 0;
    p.zero_tail = true;
    assert!(inactivity_progress_valid(&p, current, limits));
    p.lineage_matches = false;
    assert!(!inactivity_progress_valid(&p, current, limits));
    assert!(inactivity_position_current((8, 12), current));
    assert!(!inactivity_position_current((7, 12), current));
    assert!(!inactivity_position_current((8, 11), current));
}

#[test]
fn dormant_page_keeps_exact_row_and_byte_bounds() {
    use cma_core_store::agent_log_reader_rules::{inactivity_page_fits, inactivity_row_size};

    assert!(inactivity_page_fits(8, 4, 12));
    assert!(!inactivity_page_fits(8, 5, 12));
    assert!(!inactivity_page_fits(8, 0, 12));
    assert!(!inactivity_page_fits(u64::MAX, 1, u64::MAX));
    assert_eq!(
        inactivity_row_size(16_777_216, 16_777_216),
        Some(16_777_216)
    );
    assert_eq!(inactivity_row_size(16_777_217, 16_777_216), None);
    assert_eq!(inactivity_row_size(0, 16_777_216), None);
    assert_eq!(inactivity_row_size(-1, 16_777_216), None);
}

#[test]
fn publication_witness_is_bounded_and_strictly_ordered() {
    use cma_core_store::agent_log_reader_rules::{
        bounded_read_bytes, publication_witness_count, publication_witness_is_older,
    };

    assert!(publication_witness_count(0));
    assert!(publication_witness_count(1));
    assert!(publication_witness_count(2));
    assert!(!publication_witness_count(3));
    assert!(publication_witness_is_older(8, 7));
    assert!(!publication_witness_is_older(8, 8));
    assert!(!publication_witness_is_older(8, 9));
    assert!(publication_witness_is_older(i64::MAX, i64::MIN));
    assert_eq!(bounded_read_bytes(0, 16_384, 16_384), Some(16_384));
    assert_eq!(bounded_read_bytes(0, 16_385, 16_384), None);
}

#[test]
fn current_publication_binds_the_agent_and_source_position() {
    use cma_core_store::agent_log_reader_rules::{
        publication_position_matches, publication_witness_eligible, PublicationPosition,
        PublicationResultPosition,
    };

    let receipt = PublicationPosition {
        agent: "agt",
        incarnation: "original",
        head_revision: 4,
        last_seq: 9,
        active_ordinal: 2,
    };
    let mut head = PublicationPosition {
        agent: "agt",
        incarnation: "original",
        head_revision: 7,
        last_seq: 9,
        active_ordinal: 2,
    };
    let check = |head: &PublicationPosition<'_>, revision, last_seq, agent| {
        publication_position_matches(
            &receipt,
            head,
            PublicationResultPosition { revision, last_seq },
            agent,
        )
    };
    let current = ("original", 5, 9);
    assert!(publication_witness_eligible(2, "agt", "agt"));
    assert!(!publication_witness_eligible(1, "agt", "agt"));
    assert!(!publication_witness_eligible(2, "foreign", "agt"));
    assert!(check(&head, Some(5), Some(9), current));
    assert!(!check(&head, None, Some(9), current));
    assert!(!check(&head, Some(5), Some(9), ("original", 5, 10)));
    assert!(!check(&head, Some(5), Some(9), ("other", 5, 9)));
    head.head_revision = 3;
    assert!(!check(&head, Some(5), Some(9), current));
    head.head_revision = 7;
    head.active_ordinal = 3;
    assert!(!check(&head, Some(5), Some(9), current));
    head.active_ordinal = 2;
    head.agent = "foreign";
    assert!(!check(&head, Some(5), Some(9), current));
}

#[test]
fn active_tail_requires_the_complete_range_and_measured_bytes() {
    use cma_core_store::{
        agent_log_reader_rules::active_tail_complete, agent_log_storage::active_tail_source_filter,
    };

    assert_eq!(
        active_tail_source_filter("agt", 7, 9),
        doc! {"agent_id": "agt", "seq": {"$gte": 7_i64, "$lte": 9_i64}},
    );
    assert!(active_tail_complete(10, 9, 57, 57));
    assert!(active_tail_complete(10, 9, 0, 0));
    assert!(!active_tail_complete(9, 9, 57, 57));
    assert!(!active_tail_complete(11, 9, 57, 57));
    assert!(!active_tail_complete(10, 9, 56, 57));
    assert!(!active_tail_complete(10, 9, 58, 57));
    assert!(!active_tail_complete(i64::MIN, i64::MAX, 0, 0));
}

#[test]
fn active_proof_fences_the_exact_incarnation_and_strictly_older_revisions() {
    use cma_core_store::{
        agent_log_reader_rules::{
            active_proof_state, active_proof_write_confirmed, ActiveProofState,
        },
        agent_log_storage::{active_proof_filter, ACTIVE_PROOFS},
    };
    use ActiveProofState::{Corrupt, Current, Stale};

    assert_eq!(ACTIVE_PROOFS, "agent_log_active_proofs_v1");
    assert_eq!(
        active_proof_filter("agt", "original", 8, 10),
        doc! {
            "_id": "agt",
            "head.incarnation": "original",
            "$or": [
                { "head.revision": { "$lt": 8_i64 } },
                { "head.revision": 8_i64, "agent_revision": { "$lt": 10_i64 } },
            ],
        },
    );
    assert_eq!(active_proof_state((8, 10), (8, 10), true, true), Current);
    assert_eq!(active_proof_state((8, 9), (8, 10), true, true), Stale);
    assert_eq!(active_proof_state((7, 10), (8, 10), true, false), Stale);
    assert_eq!(active_proof_state((8, 9), (8, 10), true, false), Corrupt);
    assert_eq!(active_proof_state((7, 11), (8, 10), true, false), Corrupt);
    assert_eq!(active_proof_state((9, 9), (8, 10), true, false), Corrupt);
    assert_eq!(active_proof_state((7, 9), (8, 10), false, false), Corrupt);
    assert!(active_proof_write_confirmed(1, false));
    assert!(active_proof_write_confirmed(0, true));
    assert!(!active_proof_write_confirmed(0, false));
    assert!(!active_proof_write_confirmed(2, false));
}

#[test]
fn prepared_active_proof_preserves_existing_evidence_and_the_aggregate_fence() {
    use cma_core_store::{
        agent_log_reader_rules::{prepared_active_proof, PreparedActiveProof},
        agent_log_storage::prepared_active_agent_write,
    };

    assert_eq!(
        prepared_active_agent_write("agt", 12, "original", 7),
        (
            doc! {
                "_id": "agt",
                "revision": 12_i64,
                "agent_log_incarnation": "original",
                "agent_log_head_revision": 7_i64,
            },
            doc! { "$set": { "agent_log_head_revision": 7_i64 } },
        ),
    );
    assert_eq!(prepared_active_proof(None), PreparedActiveProof::Publish);
    assert_eq!(
        prepared_active_proof(Some(true)),
        PreparedActiveProof::Retain
    );
    assert_eq!(
        prepared_active_proof(Some(false)),
        PreparedActiveProof::Conflict
    );
}

#[test]
fn rollout_gate_preserves_admission_and_replacement_boundaries() {
    use cma_core_store::agent_log_reader_rules::{
        gate_admission, gate_policy_matches, gate_successor_revision, gate_write_matched,
        GateAdmission,
    };

    assert_eq!(gate_admission(true, 0), GateAdmission::Fence);
    assert_eq!(gate_admission(true, i64::MAX - 1), GateAdmission::Fence);
    assert_eq!(gate_admission(true, i64::MAX), GateAdmission::Exhausted);
    assert_eq!(gate_admission(false, i64::MAX), GateAdmission::Closed);
    assert_eq!(gate_successor_revision(-1), None);
    assert_eq!(gate_successor_revision(0), Some(1));
    assert_eq!(gate_successor_revision(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(gate_successor_revision(i64::MAX), None);
    assert!(gate_policy_matches(0, 0, "", "seed-a"));
    assert!(gate_policy_matches(3, 3, "seed-a", "seed-a"));
    assert!(!gate_policy_matches(3, 3, "seed-a", ""));
    assert!(!gate_policy_matches(3, 3, "seed-a", "seed-b"));
    assert!(!gate_policy_matches(3, 2, "", "seed-a"));
    assert!(!gate_write_matched(0));
    assert!(gate_write_matched(1));
    assert!(!gate_write_matched(2));
}

#[test]
fn preparation_slots_respect_holder_precedence_and_exact_expiry() {
    use cma_core_store::agent_log_reader_rules::{
        preparation_expiry, preparation_slot_matches, select_preparation_slot,
        PreparationSlotClaim::*, PreparationSlotObservation,
    };

    let slot = |holder_matches, fingerprint_matches, expires_at| PreparationSlotObservation {
        holder_matches,
        fingerprint_matches,
        expires_at,
    };
    assert_eq!(select_preparation_slot(&[], 5, 1), Append);
    assert_eq!(
        select_preparation_slot(&[slot(false, false, 6)], 5, 1),
        Busy
    );
    assert_eq!(
        select_preparation_slot(&[slot(false, false, 6)], 5, 2),
        Append
    );
    assert_eq!(
        select_preparation_slot(&[slot(false, false, 5), slot(false, false, 4)], 5, 2),
        ReplaceExpired(0),
    );
    assert_eq!(
        select_preparation_slot(&[slot(false, false, 6), slot(false, false, 5)], 5, 2),
        ReplaceExpired(1),
    );
    assert_eq!(
        select_preparation_slot(&[slot(false, false, 5), slot(true, true, 6)], 5, 2),
        Reclaim(1),
    );
    assert_eq!(
        select_preparation_slot(&[slot(false, false, 5), slot(true, false, 4)], 5, 2),
        FingerprintConflict(1),
    );
    assert_eq!(
        select_preparation_slot(&[slot(true, false, 5)], 5, 2),
        FingerprintConflict(0)
    );
    assert_eq!(
        select_preparation_slot(&[slot(true, true, 5)], 5, 1),
        Reclaim(0)
    );

    assert_eq!(preparation_expiry(0), Some(120_000));
    assert_eq!(preparation_expiry(7), Some(120_007));
    assert_eq!(preparation_expiry(i64::MIN), Some(i64::MIN + 120_000));
    assert_eq!(preparation_expiry(i64::MAX - 120_000), Some(i64::MAX));
    assert_eq!(preparation_expiry(i64::MAX - 119_999), None);

    let requested = ("holder-a", 7, 100);
    assert!(preparation_slot_matches(
        ("holder-a", 7, 80),
        requested,
        true
    ));
    assert!(preparation_slot_matches(requested, requested, true));
    assert!(!preparation_slot_matches(
        ("holder-a", 7, 101),
        requested,
        true
    ));
    assert!(!preparation_slot_matches(
        ("holder-a", 6, 80),
        requested,
        true
    ));
    assert!(!preparation_slot_matches(
        ("holder-b", 7, 80),
        requested,
        true
    ));
    assert!(!preparation_slot_matches(
        ("holder-a", 7, 80),
        requested,
        false
    ));
}

#[test]
fn preparation_slot_commands_preserve_server_time_and_literal_data() {
    use cma_core_store::agent_log_storage::rollout_slots::{
        consumption_documents, renewal_documents, Slot, SlotClaim,
    };
    use mongodb::bson::{self, spec::BinarySubtype, Binary, DateTime};

    let gate = "agent_log_segments_v1";
    let old_expiry = DateTime::from_millis(121_000);
    let new_expiry = DateTime::from_millis(122_000);
    let slot = Slot {
        holder: "$$NOW".to_owned(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![7; 32],
        },
        fence: 9,
        expires_at: new_expiry,
    };
    let encoded = doc! {
        "holder": "$$NOW", "fingerprint": slot.fingerprint.clone(),
        "fence": 9_i64, "expires_at": new_expiry,
    };
    assert_eq!(bson::serialize_to_document(&slot).unwrap(), encoded);
    let mut unknown = encoded.clone();
    unknown.insert("unexpected", true);
    assert!(bson::deserialize_from_document::<Slot>(unknown).is_err());

    let slots = [slot.clone()];
    let claim = SlotClaim {
        gate,
        revision: 3,
        admission_fence: 8,
        replaced_expiry: Some(old_expiry),
        slots: &slots,
        slot: &slot,
    };
    let expected_claim_pipeline = vec![doc! { "$set": {
        "slots": { "$map": {
            "input": { "$literal": [encoded.clone()] }, "as": "slot",
            "in": { "$cond": [
                { "$eq": ["$$slot.fence", 9_i64] },
                { "$mergeObjects": [
                    "$$slot", { "expires_at": { "$min": [
                        new_expiry, { "$add": ["$$NOW", 120_000_i64] },
                    ]}},
                ] },
                "$$slot",
            ] },
        }},
        "admission_fence": 9_i64,
    }}];
    assert_eq!(
        claim.documents().unwrap(),
        (
            doc! {
                "_id": gate, "format_version": 1_i64, "revision": 3_i64, "admission_fence": 8_i64,
                "$expr": { "$and": [
                    { "$gt": [new_expiry, "$$NOW"] }, { "$lte": [old_expiry, "$$NOW"] },
                ]},
            },
            expected_claim_pipeline.clone()
        ),
    );
    assert_eq!(
        SlotClaim {
            replaced_expiry: None,
            ..claim
        }
        .documents()
        .unwrap(),
        (
            doc! {
                "_id": gate, "format_version": 1_i64, "revision": 3_i64, "admission_fence": 8_i64,
                "$expr": { "$and": [{ "$gt": [new_expiry, "$$NOW"] }] },
            },
            expected_claim_pipeline
        ),
    );

    let current = Slot {
        expires_at: old_expiry,
        ..slot.clone()
    };
    let current_document = doc! {
        "holder": "$$NOW", "fingerprint": slot.fingerprint.clone(),
        "fence": 9_i64, "expires_at": old_expiry,
    };
    assert_eq!(
        renewal_documents(gate, &current, &slot).unwrap(),
        (
            doc! {
                "_id": gate, "format_version": 1_i64,
                "slots": { "$elemMatch": current_document.clone() },
                "$expr": { "$and": [
                    { "$gt": [old_expiry, "$$NOW"] },
                    { "$gte": [new_expiry, old_expiry] },
                    { "$lte": [old_expiry, { "$add": ["$$NOW", 120_000_i64] }] },
                ]},
            },
            vec![doc! { "$set": { "slots": { "$map": {
                "input": "$slots", "as": "slot",
                "in": { "$cond": [
                    { "$eq": ["$$slot.fence", 9_i64] },
                    { "$mergeObjects": [
                        "$$slot", { "expires_at": { "$min": [
                            new_expiry, { "$add": ["$$NOW", 120_000_i64] },
                        ]}},
                    ] },
                    "$$slot",
                ] },
            }}}}]
        ),
    );
    assert_eq!(
        consumption_documents(gate, &current).unwrap(),
        (
            doc! {
                "_id": gate, "format_version": 1_i64, "slots": { "$elemMatch": current_document },
                "$expr": { "$gt": [old_expiry, "$$NOW"] },
            },
            doc! { "$pull": { "slots": { "holder": "$$NOW", "fence": 9_i64 } } }
        ),
    );
}

#[test]
fn publication_admission_preserves_the_wire_record() {
    use cma_core_store::{
        agent_log_reader_rules::{admission_gate_evidence_valid, publication_request_fits},
        agent_log_segments::MAX_SEQUENCE,
        agent_log_storage::publication_admission::{publication_identity, Admission, GateName},
    };
    use mongodb::bson::{spec::BinarySubtype, Binary};

    assert_eq!(publication_identity("é", "inc", "猫"), "2:é:inc:3:猫");
    assert_eq!(
        publication_identity("é:x", "i:nc", "0123456789:"),
        "4:é:x:i:nc:11:0123456789:"
    );
    assert_eq!(GateName::Segments.as_str(), "agent_log_segments_v1");
    assert_eq!(
        GateName::CapacityRecovery.as_str(),
        "agent_log_capacity_recovery_v1"
    );
    assert!(publication_request_fits(512, 64));
    assert!(!publication_request_fits(0, 64));
    assert!(!publication_request_fits(513, 64));
    assert!(!publication_request_fits(512, 65));
    assert!(admission_gate_evidence_valid(
        (true, 1),
        true,
        Some((true, 1))
    ));
    assert!(!admission_gate_evidence_valid(
        (true, 1),
        true,
        Some((true, 0))
    ));
    assert!(!admission_gate_evidence_valid(
        (true, 1),
        false,
        Some((true, 1))
    ));

    let incarnation = "a".repeat(64);
    let row = doc! {
        "_id": format!("3:agt:{incarnation}:3:key"),
        "format_version": 1_i64,
        "agent_id": "agt",
        "incarnation": &incarnation,
        "owner": "owner",
        "publication_key": "key",
        "fingerprint": Binary { subtype: BinarySubtype::Generic, bytes: vec![0; 32] },
        "appended_at": "2026-01-01T00:00:00Z",
        "expected_agent_revision": 0_i64,
        "expected_seq": MAX_SEQUENCE,
        "admitted_at": "2026-01-01T00:00:01Z",
        "kind": "activation",
        "writer_gate": { "name": "agent_log_segments_v1", "revision": 1_i64 },
        "recovery_gate": Bson::Null,
    };
    let decoded = Admission::read(row.clone()).unwrap();
    assert_eq!(mongodb::bson::serialize_to_document(&decoded).unwrap(), row);
    for (name, value) in [
        ("_id", Bson::String(format!("03:agt:{incarnation}:3:key"))),
        ("_id", Bson::String(format!("3:agt:{incarnation}:3:kex"))),
        ("agent_id", Bson::String("any".into())),
        ("incarnation", Bson::String("b".repeat(64))),
        ("format_version", Bson::Int32(1)),
        ("expected_agent_revision", Bson::Int64(-1)),
        ("expected_seq", Bson::Int64(MAX_SEQUENCE + 1)),
        ("incarnation", Bson::String("a".repeat(63))),
        ("publication_key", Bson::String(String::new())),
        ("owner", Bson::String("a".repeat(513))),
        ("admitted_at", Bson::String("unknown".to_owned())),
        ("unknown", Bson::Boolean(true)),
        ("kind", Bson::String("capacity_recovery".to_owned())),
    ] {
        let mut invalid = row.clone();
        invalid.insert(name, value);
        assert!(
            matches!(Admission::read(invalid), Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(message))
            if message == "Agent log segment identity, format or integrity is invalid")
        );
    }
    let mut missing_recovery = row.clone();
    missing_recovery.remove("recovery_gate");
    assert!(Admission::read(missing_recovery).is_err());

    let mut recovery = row;
    recovery.insert("kind", "capacity_recovery");
    recovery.insert(
        "recovery_gate",
        doc! { "name": "agent_log_capacity_recovery_v1", "revision": 2_i64 },
    );
    assert!(Admission::read(recovery.clone()).is_ok());
    recovery.insert(
        "recovery_gate",
        doc! { "name": "agent_log_segments_v1", "revision": 2_i64 },
    );
    assert!(Admission::read(recovery).is_err());
}

#[test]
fn publication_admission_permits_only_the_bound_request_and_live_position() {
    use cma_core_store::agent_log_reader_rules::{
        admission_gate_policy, classify_admission_read, pending_worker_key,
        publication_permit_valid, AdmissionRead, PublicationBinding,
    };

    let expected = PublicationBinding {
        agent: "agt",
        incarnation: "creation",
        owner: "owner",
        key: "original-request",
        appended_at: "2026-01-01T00:00:00Z",
    };
    let mut row = PublicationBinding { ..expected };
    assert_eq!(
        classify_admission_read(&row, &expected, true),
        AdmissionRead::Current
    );
    assert_eq!(
        classify_admission_read(&row, &expected, false),
        AdmissionRead::Conflict
    );
    row.appended_at = "2026-01-01T00:00:01Z";
    assert_eq!(
        classify_admission_read(&row, &expected, true),
        AdmissionRead::Conflict
    );
    row.incarnation = "different";
    assert_eq!(
        classify_admission_read(&row, &expected, true),
        AdmissionRead::Corrupt
    );
    assert_eq!(
        classify_admission_read(&row, &expected, false),
        AdmissionRead::Corrupt
    );
    assert!(publication_permit_valid(true, (3, 7), (3, 7), 9));
    assert!(publication_permit_valid(
        true,
        (3, 7),
        (i64::MAX as u64, 9),
        9
    ));
    assert!(!publication_permit_valid(
        true,
        (3, 7),
        (i64::MAX as u64 + 1, 9),
        9
    ));
    assert!(!publication_permit_valid(true, (3, 7), (2, 7), 9));
    assert!(!publication_permit_valid(true, (3, 7), (3, 6), 9));
    assert!(!publication_permit_valid(true, (3, 7), (3, 10), 9));
    assert!(!publication_permit_valid(false, (3, 7), (3, 7), 9));

    let ordinary = admission_gate_policy(false, false);
    let recovery = admission_gate_policy(true, false);
    let pending = admission_gate_policy(false, true);
    assert_eq!(
        (
            ordinary.allow_existing,
            ordinary.fence_recovery,
            ordinary.store_recovery
        ),
        (true, false, false)
    );
    assert_eq!(
        (
            recovery.allow_existing,
            recovery.fence_recovery,
            recovery.store_recovery
        ),
        (true, true, true)
    );
    assert_eq!(
        (
            pending.allow_existing,
            pending.fence_recovery,
            pending.store_recovery
        ),
        (false, true, false)
    );

    assert_eq!(
        cma_core_store::agent_log_storage::publication_admission::PENDING_WORKER_PREFIX,
        "pending-worker:v1:",
    );
    assert!(pending_worker_key("pending-worker:v1:"));
    assert!(pending_worker_key("pending-worker:v1:猫"));
    assert!(!pending_worker_key(""));
    assert!(!pending_worker_key("pending-worker:v1"));
    assert!(!pending_worker_key("pending-worker:v2:"));
    assert!(!pending_worker_key("xpending-worker:v1:"));
}

#[test]
fn staged_evidence_preserves_limits_and_replacement() {
    use cma_core_store::{
        agent_log_reader_rules::{staged_batch_bytes, staged_insert_only, staged_record_fits},
        agent_log_storage::staged_evidence::Batch,
    };
    use layer2_core::sandbox::store::SandboxStoreError;

    assert!(staged_record_fits(262_144));
    assert!(!staged_record_fits(262_145));
    assert_eq!(
        staged_batch_bytes(63, 900_000, None, 148_576),
        Some(1_048_576)
    );
    assert_eq!(staged_batch_bytes(64, 900_000, None, 148_576), None);
    assert_eq!(
        staged_batch_bytes(64, 1_048_576, Some(200), 150),
        Some(1_048_526)
    );
    assert_eq!(staged_batch_bytes(64, 1_048_576, Some(200), 201), None);
    assert_eq!(staged_batch_bytes(1, 7, Some(8), 1), None);
    assert_eq!(staged_batch_bytes(3, usize::MAX, None, 1), None);
    assert!(staged_insert_only("output_change"));
    assert!(!staged_insert_only("output_change_v2"));
    assert!(!staged_insert_only("tool_output"));

    let mut batch = Batch::default();
    for id in ["a", "b", "c", "d"] {
        batch
            .insert(doc! { "_id": id, "value": "old" }, 262_144)
            .unwrap();
    }
    assert!(
        matches!(batch.insert(doc! {"_id": "e"}, 1), Err(SandboxStoreError::Unavailable(message))
        if message == "Agent log staged evidence exceeds its bounded write budget")
    );
    assert!(batch.get("e").is_none());
    batch
        .insert(doc! { "_id": "a", "value": "new" }, 262_143)
        .unwrap();
    assert_eq!(batch.get("a").unwrap().get_str("value").unwrap(), "new");
    assert_eq!(batch.get("b").unwrap().get_str("value").unwrap(), "old");
    assert!(batch.fits(&doc! { "_id": "e" }, 1).unwrap());
    assert!(matches!(
        batch.insert(doc! { "_id": 1 }, 1),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn staged_write_plan_keeps_order_and_preserves_the_first_error_position() {
    use cma_core_store::agent_log_storage::staged_evidence::rules::{
        batch_steps, BatchRow, BatchStep, BatchWrite,
    };

    let first = doc! {"_id": "a", "kind": "output_change"};
    let malformed = doc! {"_id": "b"};
    let last = doc! {"_id": "c", "kind": "review_snapshot"};
    let rows = [&first, &malformed, &last].map(|row| BatchRow {
        key: row.get_str("_id").unwrap(),
        kind: row.get_str("kind").ok(),
        row,
    });
    let steps = batch_steps(&rows);
    assert!(matches!(
        steps.as_slice(),
        [
            BatchStep::Write {row: inserted, write: BatchWrite::Insert},
            BatchStep::InvalidRow,
            BatchStep::Write {
                row: replaced,
                write: BatchWrite::Replace { filter: ("_id", "c"), upsert: true },
            },
        ] if *inserted == &first && *replaced == &last
    ));
    assert!(batch_steps::<mongodb::bson::Document>(&[]).is_empty());
}

#[test]
fn agent_log_read_plans_keep_exact_point_and_snapshot_inputs() {
    use cma_core_store::agent_log_storage::read_plan::{agent_point, legacy_point};

    let current = agent_point("agent-a", false);
    assert_eq!(current.identity, ("_id", "agent-a"));
    assert!(!current.snapshot);
    let key = doc! { "agent_id": "agent-a", "seq": 7_i64 };
    let projected = legacy_point(key.clone(), true, true);
    assert_eq!(projected.filter, key);
    assert_eq!(projected.projection, Some(("_id", 1)));
    assert!(projected.snapshot);
    let full = legacy_point(key.clone(), false, false);
    assert_eq!(full.filter, key);
    assert_eq!(full.projection, None);
    assert!(!full.snapshot);
}

#[test]
fn agent_log_read_plans_keep_witness_order_bounds_and_optional_options() {
    use cma_core_store::agent_log_storage::read_plan::{
        captured_points, legacy_scan, presence, preview,
    };

    let presence = presence(false);
    assert_eq!(presence.collation_locale, "simple");
    assert_eq!(presence.omit, ("_id", 0));
    assert_eq!(presence.witness, ("found", "$literal", true));
    assert_eq!(presence.timeout_seconds, 5);
    assert!(!presence.snapshot);

    let point = doc! { "agent_id": "agent-a", "seq": { "$in": [3_i64, 9_i64] } };
    let points = captured_points(point.clone(), true);
    assert_eq!(points.filter, point);
    assert_eq!(points.sort, ("seq", 1));
    assert_eq!(
        (points.limit, points.batch, points.snapshot),
        (33, Some(32), true)
    );

    let payload = doc! { "payload": 1 };
    let sort = doc! { "seq": 1 };
    let selected = preview(
        point.clone(),
        payload.clone(),
        Some(sort.clone()),
        7,
        Some("agent_log_sequence"),
    );
    assert_eq!(
        (selected.filter, selected.projection),
        (point.clone(), payload.clone())
    );
    assert_eq!(
        (selected.sort, selected.skip, selected.hint),
        (Some(sort), Some(7), Some("agent_log_sequence"))
    );
    assert!(selected.snapshot);
    let full = preview(
        point,
        payload,
        None::<mongodb::bson::Document>,
        0,
        None::<&str>,
    );
    assert_eq!((full.sort, full.skip, full.hint), (None, None, None));
    assert!(full.snapshot);

    let scan = legacy_scan("agent-a", -31, Some(17), false);
    assert_eq!(scan.filter, ("agent_id", "agent-a"));
    assert_eq!(scan.sort, ("seq", 1));
    assert_eq!(
        (scan.limit, scan.batch, scan.snapshot),
        (-31, Some(17), false)
    );
}

#[test]
fn agent_log_range_plans_keep_inclusive_and_outside_bounds() {
    use cma_core_store::agent_log_storage::read_plan::{outside_range, segment_rows, source_key};

    let segment = segment_rows("agent-a", 15, 15, true);
    assert_eq!(segment.identity, ("agent_id", "agent-a"));
    assert_eq!(segment.sequence, "seq");
    assert_eq!((segment.lower, segment.upper), (("$gte", 15), ("$lte", 15)));
    assert_eq!(
        (segment.sort, segment.limit, segment.batch),
        (1, 10_129, 64)
    );
    assert_eq!(segment.index, "agent_log_sequence");
    assert!(segment.snapshot);

    let key = source_key("agt_文", "legacy-source-index", false);
    assert_eq!(key.field, "agent_id");
    assert_eq!(
        format!("{}{}", key.id, key.suffix).as_bytes(),
        b"agt_\xe6\x96\x87\0"
    );
    assert_eq!(key.index, "legacy-source-index");
    assert!(!key.presence.snapshot);

    let outside = outside_range("agent-a", 17, true);
    assert_eq!(outside.identity, ("agent_id", "agent-a"));
    assert_eq!((outside.either, outside.sequence), ("$or", "seq"));
    assert_eq!((outside.below, outside.above), (("$lt", 1), ("$gt", 17)));
    assert_eq!(outside.index, "agent_log_sequence");
    assert!(outside.presence.snapshot);
}

#[test]
fn legacy_integrity_exact_byte_count_and_quarantine_plan() {
    use cma_core_store::agent_log_storage::legacy_integrity_rules::{
        encoded_byte_count, quarantine_write, LegacyQuarantine,
    };

    assert_eq!(encoded_byte_count(0), Some(0));
    assert_eq!(encoded_byte_count(19), Some(19));
    assert_eq!(encoded_byte_count(usize::MAX as u64), Some(usize::MAX));
    if usize::BITS < u64::BITS {
        assert_eq!(encoded_byte_count(u64::MAX), None);
    }
    let plan = quarantine_write(LegacyQuarantine {
        agent_id: "agent-a",
        creation_key: "creation",
        creation_fingerprint: "fingerprint",
        created_at: "time",
        workspace_id: "workspace-a",
        observed_head: 67,
    });
    assert_eq!(plan.identity, ("_id", "agent-a"));
    assert_eq!(plan.creation_key, ("record.creation_key", "creation"));
    assert_eq!(
        plan.creation_fingerprint,
        ("record.creation_fingerprint", "fingerprint")
    );
    assert_eq!(plan.created_at, ("record.created_at", "time"));
    assert_eq!(plan.workspace, ("record.workspace_id", "workspace-a"));
    assert_eq!(plan.minimum_head, ("last_seq", "$gte", 67));
    assert_eq!(plan.update, "$set");
    assert_eq!(plan.quarantine, "agent_log_integrity_quarantine_v1");
    assert_eq!(plan.format, ("format", 1));
    assert_eq!(plan.reason, ("reason", "integrity_validation_failed"));
    assert_eq!(plan.observed, ("observed_head", 67));
}

#[test]
fn retention_uses_exact_scope_schema_markers_and_sidecar_order() {
    use cma_core_store::agent_log_storage::retention_plan::{
        next_sidecar, probe_agent, scan, ObservedSchema, SidecarStep,
    };

    let scan = scan("sandbox-a");
    assert_eq!(scan.either, "$or");
    assert_eq!(scan.owners, ["sandbox_id", "record.sandbox_id"]);
    assert_eq!(scan.sandbox, "sandbox-a");
    assert_eq!((scan.id, scan.schema), ("_id", "document_schema_version"));
    assert_eq!(
        scan.markers,
        [
            "agent_log_format",
            "agent_log_incarnation",
            "agent_log_head_revision"
        ]
    );
    assert_eq!((scan.include, scan.batch), (1, 16));

    let agent = Some("agent-a");
    for schema in [
        ObservedSchema::Missing,
        ObservedSchema::Int32(1),
        ObservedSchema::Int64(1),
    ] {
        assert_eq!(probe_agent(schema, (false, false, false), agent), agent);
    }
    for marker in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        assert_eq!(probe_agent(ObservedSchema::Missing, marker, agent), None);
    }
    assert_eq!(
        probe_agent(ObservedSchema::Int32(2), (false, false, false), agent),
        None
    );
    assert_eq!(
        probe_agent(ObservedSchema::Other, (false, false, false), agent),
        None
    );
    assert_eq!(
        probe_agent(ObservedSchema::Missing, (false, false, false), None),
        None
    );

    let names = ["policy", HEADS, PROJECTIONS, "evidence"];
    assert!(matches!(
        next_sidecar(&names, 0, "policy", false),
        SidecarStep::Probe {
            collection: HEADS,
            field: "_id",
            projection: ("_id", 1),
            next: 2
        }
    ));
    assert!(matches!(
        next_sidecar(&names, 2, "policy", true),
        SidecarStep::Keep
    ));
    assert!(matches!(
        next_sidecar(&names, 2, "policy", false),
        SidecarStep::Probe {
            collection: PROJECTIONS,
            field: "_id",
            next: 3,
            ..
        }
    ));
    assert!(matches!(
        next_sidecar(&names, 3, "policy", false),
        SidecarStep::Probe {
            collection: "evidence",
            field: "agent_id",
            next: 4,
            ..
        }
    ));
    assert!(matches!(
        next_sidecar(&names, 4, "policy", false),
        SidecarStep::Complete
    ));
}

#[test]
fn retention_starts_at_the_head_before_trying_other_sidecars() {
    use cma_core_store::agent_log_storage::retention_plan::{
        first_sidecar, next_sidecar, SidecarStep, HEADS,
    };

    let names = [HEADS, "evidence"];
    let SidecarStep::Probe {
        collection: HEADS,
        field: "_id",
        projection: ("_id", 1),
        next,
    } = first_sidecar(&names, "policy")
    else {
        panic!("the first read must inspect the Agent log head");
    };
    assert!(matches!(
        next_sidecar(&names, next, "policy", true),
        SidecarStep::Keep
    ));
    assert!(matches!(
        next_sidecar(&names, next, "policy", false),
        SidecarStep::Probe {
            collection: "evidence",
            field: "agent_id",
            next: 2,
            ..
        }
    ));
    assert!(matches!(
        first_sidecar(&["policy"], "policy"),
        SidecarStep::Complete
    ));
}

#[test]
fn publication_and_tail_queries_preserve_the_original_ranges() {
    use cma_core_store::agent_log_storage::{
        active_tail_source_filter,
        publication_read_plan::{active_tail, captured_point, publication},
    };

    let query = publication("agent-a", "generation-a", 17, "publication-index");
    assert_eq!(query.identity, ("agent_id", "agent-a"));
    assert_eq!(query.incarnation, ("incarnation", "generation-a"));
    assert_eq!(query.revision, ("head_revision", "$lte", 17));
    assert_eq!(query.direction, -1);
    assert_eq!(query.index, "publication-index");
    assert_eq!((query.limit, query.batch, query.timeout_ms), (-2, 2, 1000));
    assert_eq!(
        active_tail_source_filter("a", 7, 7),
        doc! { "agent_id": "a", "seq": { "$gte": 7_i64, "$lte": 7_i64 } }
    );
    let tail = active_tail("a", 7, 11, 6, true);
    assert_eq!(tail.filter.identity, ("agent_id", "a"));
    assert_eq!(
        (tail.filter.lower, tail.filter.upper),
        (("$gte", 7), ("$lte", 11))
    );
    assert_eq!(
        (tail.order, tail.limit, tail.batch, tail.snapshot),
        (1, 6, 64, true)
    );
    let point = captured_point("a", 19, false);
    assert_eq!(
        (point.identity, point.sequence),
        (("agent_id", "a"), ("seq", 19))
    );
    assert!(!point.snapshot);
}

#[test]
fn agent_log_gate_write_plans_keep_distinct_filters() {
    use cma_core_store::agent_log_storage::write_plan::{gate_increment, gate_replacement};

    let replacement = gate_replacement("agent-a", 5, 19);
    assert_eq!(replacement.collection, "agent_log_gates");
    assert_eq!(replacement.identity, ("_id", "agent-a"));
    assert_eq!(replacement.format, ("format_version", 1));
    assert_eq!(replacement.revision, ("revision", 5));
    assert_eq!(replacement.admission, ("admission_fence", 19));
    let enabled = gate_increment("agent-a", 17, 23);
    assert_eq!(enabled.fence.revision, ("revision", 17));
    assert_eq!(enabled.fence.admission, ("admission_fence", 23));
    assert_eq!(enabled.policy, ("policy.enabled", true));
    assert_eq!((enabled.update, enabled.delta), ("$inc", 1));
}

#[test]
fn dormant_read_plans_keep_metadata_and_exact_boundaries() {
    use cma_core_store::agent_log_storage::inactivity::rules::{
        page_rows, page_sizes, point_size, tip, version, VersionFallback,
    };

    let version = version();
    assert_eq!(
        (version.condition, version.in_types, version.type_of),
        ("$cond", "$in", "$type")
    );
    assert_eq!(version.source, "$document_schema_version");
    assert_eq!(version.integer_types, ["int", "long"]);
    assert!(matches!(version.fallback, VersionFallback::Null));

    let tip = tip("agent-a");
    assert_eq!(tip.identity, ("agent_id", "agent-a"));
    assert_eq!(tip.sort, ("seq", -1));
    assert_eq!(tip.hint, "agent_log_sequence");
    assert_eq!(tip.metadata.omit_id, ("_id", 0));
    assert_eq!(tip.metadata.sequence, ("seq", 1));
    assert_eq!(tip.metadata.schema, "document_schema_version");

    let page = page_sizes("agent-a", Some(13));
    assert_eq!(page.filter.identity, ("agent_id", "agent-a"));
    assert_eq!(page.filter.sequence, Some(("seq", "$gt", 13)));
    assert_eq!(page.stages, ["$match", "$sort", "$limit", "$project"]);
    assert_eq!((page.sort, page.limit), (("seq", 1), 128));
    assert_eq!(
        (
            page.bytes.field,
            page.bytes.long,
            page.bytes.bson_size,
            page.bytes.root
        ),
        ("bytes", "$toLong", "$bsonSize", "$$ROOT")
    );
    assert!(page_sizes("agent-a", None).filter.sequence.is_none());

    let point = point_size("row-a", "agent-a");
    assert_eq!(
        (point.identity, point.agent),
        (("_id", "row-a"), ("agent_id", "agent-a"))
    );
    assert_eq!(point.stages, ["$match", "$project"]);
    assert_eq!(point.omit_id, ("_id", 0));
    assert_eq!(point.schema, "document_schema_version");
    assert_eq!(point.bytes.field, "bytes");

    let source = page_rows("agent-a", 7, 7);
    assert_eq!(source.filter.identity, ("agent_id", "agent-a"));
    assert_eq!(
        (source.filter.lower, source.filter.upper),
        (("$gte", 7), ("$lte", 7))
    );
    assert_eq!((source.sort, source.hint), (1, "agent_log_sequence"));
}

#[test]
fn rollout_policy_and_gate_boundaries() {
    use cma_core_store::agent_log_segments::writer_gate::{rules, GateName, GateRecord, Policy};
    use mongodb::bson::{self, Bson};

    let valid = Policy {
        enabled: true,
        agents: vec!["same".into()],
        owners: vec!["same".into()],
        cohort_seed: "é".repeat(64),
        basis_points: 10_000,
    };
    let json = serde_json::to_string(&valid).unwrap();
    let at_limit = format!("{json}{}", " ".repeat(49_152 - json.len()));
    assert_eq!(Policy::parse(&at_limit).unwrap(), valid);
    assert!(Policy::parse(&(at_limit + " ")).is_err());
    assert!(rules::policy_json_fits(&[0; 49_152]));
    assert!(!rules::policy_json_fits(&[0; 49_153]));

    assert!(rules::token_scalars_valid("é中"));
    for invalid in ["a\u{85}b", "a\u{a0}b", "a\0b"] {
        assert!(!rules::token_scalars_valid(invalid));
    }
    assert!(rules::cohort_ids_valid(&["é".repeat(256)]));
    assert!(!rules::cohort_ids_valid(&["é".repeat(257)]));
    assert!(!rules::cohort_ids_valid(&["same".into(), "same".into()]));
    assert!(!rules::cohort_ids_valid(&["*".into()]));
    let too_long = Policy {
        cohort_seed: "é".repeat(65),
        ..valid.clone()
    };
    assert!(Policy::parse(&serde_json::to_string(&too_long).unwrap()).is_err());

    let gate = GateRecord {
        name: GateName::Segments,
        format_version: 1,
        revision: 7,
        admission_fence: 0,
        policy: valid,
        slots: vec![],
    };
    let row = bson::serialize_to_document(&gate).unwrap();
    assert_eq!(
        GateRecord::read(GateName::Segments, row.clone()).unwrap(),
        gate
    );
    assert!(GateRecord::read(GateName::CapacityRecovery, row.clone()).is_err());
    for (field, value) in [
        ("format_version", 1),
        ("revision", 7),
        ("admission_fence", 0),
    ] {
        let mut narrow = row.clone();
        narrow.insert(field, Bson::Int32(value));
        assert!(GateRecord::read(GateName::Segments, narrow).is_err());
    }
    let mut recovery = row;
    recovery.insert("_id", "agent_log_capacity_recovery_v1");
    assert!(GateRecord::read(GateName::CapacityRecovery, recovery).is_err());
    let lookup = rules::gate_lookup(GateName::CapacityRecovery);
    assert_eq!(
        (
            lookup.collection,
            lookup.id_field,
            lookup.name,
            lookup.snapshot
        ),
        ("agent_log_gates", "_id", GateName::CapacityRecovery, false)
    );
    assert_eq!(
        rules::pending_gate_order(),
        [GateName::CapacityRecovery, GateName::Segments]
    );
    assert!(!rules::pending_gate_continues(None));
    assert!(!rules::pending_gate_continues(Some(false)));
    assert!(rules::pending_gate_continues(Some(true)));
    let (tag, fields) = rules::cohort_hash_fields("seed", "agent", "created");
    assert_eq!(tag.as_bytes(), b"cma.agent-log.cohort.v1\0");
    assert_eq!(fields, ["seed", "agent", "created"]);
    let mut digest = [0u8; 32];
    digest[6..9].copy_from_slice(&[1, 2, 9]);
    assert_eq!(rules::cohort_digest_bucket(&digest), 258);
    assert_eq!(rules::cohort_digest_bucket(&[u8::MAX; 32]), 1615);
    assert!(rules::cohort_threshold(258, 259));
    assert!(!rules::cohort_threshold(258, 258));
    assert!(gate.policy.selects("same", "foreign", "created"));
    assert!(gate.policy.selects("foreign", "same", "created"));
    assert!(!Policy {
        enabled: false,
        ..gate.policy
    }
    .selects("same", "same", "created"));

    let fence = rules::gate_fence_plan(GateName::CapacityRecovery, true, 7, 3);
    assert!(
        matches!(fence, rules::FencePlan::Write { proof, admission_fence: 3 }
        if proof.name == GateName::CapacityRecovery && proof.revision == 7)
    );
    assert!(matches!(
        rules::gate_fence_plan(GateName::Segments, true, 7, i64::MAX),
        rules::FencePlan::Exhausted
    ));
    assert!(matches!(
        rules::gate_fence_plan(GateName::Segments, false, 7, i64::MAX),
        rules::FencePlan::Closed
    ));

    let current = || rules::CurrentGate {
        revision: 7,
        seed: "seed",
        admission_fence: 3,
        slots: &[9, 4],
    };
    assert!(rules::gate_replacement_plan(6, "seed", Some(current())).is_none());
    assert!(rules::gate_replacement_plan(7, "other", Some(current())).is_none());
    let next = rules::gate_replacement_plan(7, "seed", Some(current())).unwrap();
    assert_eq!(
        (next.incumbent, next.admission_fence, next.slots),
        (Some((7, 3)), 3, &[9, 4][..])
    );
    let insert = rules::gate_replacement_plan::<u8>(0, "seed", None).unwrap();
    assert_eq!(
        (insert.incumbent, insert.admission_fence, insert.slots),
        (None, 0, &[][..])
    );
}

#[test]
fn preparation_slot_custody_binds_actual_fields() {
    use cma_core_store::agent_log_storage::{
        publication_admission::rules::{AdmissionKind, DigestKind, Fingerprint, GateName},
        rollout_slots::rules::{
            bind_preparation_permit, preparation_capacity, preparation_gate, prepare_claim,
            renewed_preparation_slot, returned_slot_index, slot_fingerprint_matches,
            slot_observations, slot_write_driver, stored_preparation_slots_valid, ClaimRefusal,
            ClaimRow, PermitBinding, Slot, SlotFacts, SlotWriteFailure,
        },
    };

    assert_eq!(preparation_gate(AdmissionKind::Rollover), None);
    assert_eq!(
        preparation_gate(AdmissionKind::CapacityRecovery),
        Some(GateName::CapacityRecovery)
    );
    assert_eq!(preparation_capacity(GateName::Segments), 2);
    assert_eq!(preparation_capacity(GateName::CapacityRecovery), 1);

    let matching = [9; 32];
    let foreign = [8; 32];
    fn digest(kind: DigestKind, bytes: &[u8]) -> Fingerprint<'_> {
        Fingerprint { kind, bytes }
    }
    fn slot<'a>(
        holder: &'a str,
        kind: DigestKind,
        bytes: &'a [u8],
        fence: i64,
        expires_at: i64,
    ) -> SlotFacts<'a> {
        SlotFacts {
            holder,
            fingerprint: digest(kind, bytes),
            fence,
            expires_at,
        }
    }
    let rows = [
        slot("older", DigestKind::Generic, &foreign, 1, 7),
        slot("holder", DigestKind::Generic, &matching, 2, 11),
    ];
    let requested = digest(DigestKind::Generic, &matching);
    let wrong = digest(DigestKind::Generic, &foreign);
    assert!(stored_preparation_slots_valid(GateName::Segments, 2, &rows));
    assert!(!stored_preparation_slots_valid(
        GateName::CapacityRecovery,
        2,
        &rows
    ));
    assert!(!stored_preparation_slots_valid(
        GateName::Segments,
        1,
        &rows
    ));
    assert!(!stored_preparation_slots_valid(
        GateName::Segments,
        2,
        &[
            slot("holder", DigestKind::Generic, &matching, 1, 7),
            slot("holder", DigestKind::Generic, &matching, 2, 11),
        ],
    ));
    assert!(!stored_preparation_slots_valid(
        GateName::Segments,
        2,
        &[
            slot("older", DigestKind::Generic, &matching, 2, 7),
            slot("holder", DigestKind::Generic, &matching, 2, 11),
        ],
    ));
    assert!(!stored_preparation_slots_valid(
        GateName::Segments,
        2,
        &[slot(
            "holder",
            DigestKind::UserDefined(128),
            &matching,
            2,
            11
        )],
    ));
    for invalid in [
        slot("", DigestKind::Generic, &matching, 2, 11),
        slot("holder", DigestKind::Generic, &matching, 2, 0),
        slot("holder", DigestKind::Generic, &matching, 0, 11),
        slot("holder", DigestKind::Generic, &matching[..31], 2, 11),
    ] {
        assert!(!stored_preparation_slots_valid(
            GateName::Segments,
            2,
            &[invalid]
        ));
    }
    assert!(!slot_fingerprint_matches(&requested, &wrong));
    let observed = slot_observations(&rows, "holder", &wrong);
    assert!(observed[1].holder_matches && !observed[1].fingerprint_matches);
    assert_eq!(observed[1].expires_at, 11);

    let Ok(reclaim) = prepare_claim(GateName::Segments, &rows, "holder", &requested, 2, 8) else {
        panic!("the existing holder must win over the earlier expired slot");
    };
    assert_eq!(reclaim.rows, [ClaimRow::Existing(0), ClaimRow::Issued]);
    assert_eq!(
        (
            reclaim.replaced_expiry,
            reclaim.slot.fence,
            reclaim.slot.expires_at
        ),
        (None, 3, 120_008)
    );
    assert_eq!(
        (reclaim.slot.holder.as_str(), reclaim.slot.fingerprint.bytes),
        ("holder", matching.as_slice())
    );
    assert!(matches!(reclaim.slot.fingerprint.kind, DigestKind::Generic));
    assert!(matches!(
        prepare_claim(GateName::Segments, &rows, "holder", &wrong, i64::MAX, 8),
        Err(ClaimRefusal::Conflict),
    ));
    let Ok(replacement) = prepare_claim(GateName::Segments, &rows, "new", &requested, 2, 8) else {
        panic!("the first expired slot must be replaced");
    };
    assert_eq!(replacement.rows, [ClaimRow::Issued, ClaimRow::Existing(1)]);
    assert_eq!(replacement.replaced_expiry, Some(7));
    assert!(matches!(
        prepare_claim(GateName::Segments, &rows, "new", &requested, i64::MAX, 6),
        Err(ClaimRefusal::Busy),
    ));
    assert!(matches!(
        prepare_claim(GateName::Segments, &rows, "new", &requested, i64::MAX, 8),
        Err(ClaimRefusal::Invalid),
    ));

    assert!(matches!(
        bind_preparation_permit(
            GateName::Segments,
            &rows[1],
            AdmissionKind::Activation,
            "holder",
            &requested
        ),
        PermitBinding::Bound,
    ));
    assert!(matches!(
        bind_preparation_permit(
            GateName::CapacityRecovery,
            &rows[1],
            AdmissionKind::Activation,
            "holder",
            &requested
        ),
        PermitBinding::Conflict,
    ));
    assert!(matches!(
        bind_preparation_permit(
            GateName::Segments,
            &rows[1],
            AdmissionKind::Activation,
            "holder",
            &wrong
        ),
        PermitBinding::Conflict,
    ));
    assert!(matches!(
        bind_preparation_permit(
            GateName::Segments,
            &rows[1],
            AdmissionKind::Activation,
            "older",
            &requested
        ),
        PermitBinding::Conflict,
    ));
    assert!(matches!(
        bind_preparation_permit(
            GateName::Segments,
            &rows[1],
            AdmissionKind::Rollover,
            "holder",
            &requested
        ),
        PermitBinding::Invalid,
    ));

    let capped = [
        slot("holder", DigestKind::Generic, &matching, 1, 7),
        slot("holder", DigestKind::Generic, &matching, 2, 7),
    ];
    assert_eq!(returned_slot_index(&capped, &rows[1]), Some(1));
    assert_eq!(
        returned_slot_index(
            &capped,
            &slot("holder", DigestKind::Generic, &matching, 2, 6)
        ),
        None
    );
    let incumbent = Slot {
        holder: "holder".into(),
        fingerprint: &matching,
        fence: 2,
        expires_at: 11,
    };
    let renewed = renewed_preparation_slot(incumbent, 100).unwrap();
    assert_eq!(
        (
            renewed.holder.as_str(),
            renewed.fingerprint,
            renewed.fence,
            renewed.expires_at
        ),
        ("holder", &matching, 2, 120_100)
    );
    assert_eq!(slot_write_driver(SlotWriteFailure::Driver(29u64)), Some(29));
    assert_eq!(slot_write_driver(SlotWriteFailure::<u64>::Encoding), None);
}

#[test]
fn receipt_reconciliation_keeps_original_witness() {
    use cma_core_store::agent_log_segments::writer_reconcile::rules::*;
    use cma_core_store::agent_log_storage::publication_admission::rules::{
        DigestKind, Fingerprint,
    };

    let lookup = receipt_lookup("receipt-id", false);
    assert_eq!(
        (lookup.id_field, lookup.id, lookup.snapshot),
        ("_id", "receipt-id", false)
    );
    assert!(receipt_lookup("receipt-id", true).snapshot);
    assert!(keyed_lookup("receipt-id").snapshot);
    assert!(keyed_range(11, 12, 12));
    assert!(!keyed_range(11, 12, 13));
    assert!(!keyed_range(11, 12, 11));
    assert!(!keyed_range(i64::MAX, i64::MIN, i64::MIN));
    use layer2_core::sandbox::{AgentLogKind, AgentPreparationStage, TypedFailure};
    let equal = <AgentLogKind as PartialEq>::eq;
    let original = AgentLogKind::ConversationGap { frames: 1 };
    let changed = AgentLogKind::ConversationGap { frames: 2 };
    assert!(keyed_request_matches(
        &original, &original, "then", "then", equal
    ));
    assert!(!keyed_request_matches(
        &original, &changed, "then", "then", equal
    ));
    assert!(!keyed_request_matches(
        &original, &original, "then", "now", equal
    ));
    let payload = serde_json::json!({"type": "work_step_failed"});
    let historical = AgentLogKind::Historical {
        payload: payload.clone(),
        preparation_failure: None,
    };
    let with_evidence = AgentLogKind::Historical {
        payload,
        preparation_failure: Some((
            AgentPreparationStage::WaitForWorkspace,
            TypedFailure {
                class: "runtime_unavailable".into(),
                detail: "fixture".into(),
            },
        )),
    };
    assert_eq!(
        serde_json::to_value(&historical).unwrap(),
        serde_json::to_value(&with_evidence).unwrap()
    );
    assert!(!keyed_request_matches(
        &historical,
        &with_evidence,
        "then",
        "then",
        equal
    ));

    let digest = |kind| Fingerprint {
        kind,
        bytes: &[3u8],
    };
    let regular = || digest(DigestKind::Generic);
    let foreign = || digest(DigestKind::Reserved(0));
    assert!(!optional_digest_matches(&Some(regular()), &Some(foreign())));
    assert!(!optional_digest_matches(&Some(regular()), &None));
    let retained = ReceiptPosition {
        incarnation: "same",
        revision: 7,
        last: 15,
        ordinal: 2,
        predecessor: Some(regular()),
    };
    let advanced = ReceiptPosition {
        incarnation: "same",
        revision: 8,
        last: 16,
        ordinal: 3,
        predecessor: None,
    };
    let mismatched = ReceiptPosition {
        incarnation: "same",
        revision: 7,
        last: 16,
        ordinal: 2,
        predecessor: Some(regular()),
    };
    assert!(matches!(
        receipt_head(8, 7, &retained, &advanced),
        ReceiptHead::Predecessor(1)
    ));
    assert!(matches!(
        receipt_head(8, 7, &retained, &mismatched),
        ReceiptHead::Invalid
    ));
    let seal = SealPosition {
        agent: "agent",
        incarnation: "same",
        ordinal: 1,
        end: 13,
        digest: regular(),
    };
    assert!(receipt_predecessor_matches(
        "agent",
        "same",
        1,
        13,
        &retained.predecessor,
        &seal
    ));
    assert!(!receipt_predecessor_matches(
        "agent",
        "same",
        1,
        12,
        &retained.predecessor,
        &seal
    ));

    let position = AttemptPosition {
        revision: 9,
        expected: 11,
        first: 12,
        last: 13,
    };
    let entries = [
        EntryPosition {
            agent: "agent",
            sequence: 12,
        },
        EntryPosition {
            agent: "agent",
            sequence: 13,
        },
    ];
    assert!(attempted_receipt_matches(
        &position,
        &regular(),
        &regular(),
        "agent",
        9,
        13,
        &entries
    ));
    assert!(!attempted_receipt_matches(
        &position,
        &regular(),
        &foreign(),
        "agent",
        9,
        13,
        &entries
    ));
    assert!(!attempted_receipt_matches(
        &position,
        &regular(),
        &regular(),
        "agent",
        9,
        13,
        &entries[..1]
    ));
    let mut changed = entries;
    changed[1].sequence = 14;
    assert!(!attempted_receipt_matches(
        &position,
        &regular(),
        &regular(),
        "agent",
        9,
        13,
        &changed
    ));
    changed[1] = EntryPosition {
        agent: "other",
        sequence: 13,
    };
    assert!(!attempted_receipt_matches(
        &position,
        &regular(),
        &regular(),
        "agent",
        9,
        13,
        &changed
    ));

    let expected = RetainedReceipt {
        text: ["receipt", "agent", "same", "key", "then"],
        positions: [2, 3, 4, 5, 6, 7, 8, 1],
        fingerprint: regular(),
        predecessor: Some(regular()),
        result: regular(),
        agent: Some(regular()),
    };
    assert!(retained_receipt_matches(&expected, &expected));
    let missing = RetainedReceipt {
        text: expected.text,
        positions: expected.positions,
        fingerprint: regular(),
        predecessor: Some(regular()),
        result: regular(),
        agent: None,
    };
    assert!(!retained_receipt_matches(&expected, &missing));
    let wrong_position = RetainedReceipt {
        positions: [2, 3, 4, 5, 6, 7, 9, 1],
        ..missing
    };
    assert!(!retained_receipt_matches(
        &expected,
        &RetainedReceipt {
            agent: Some(regular()),
            ..wrong_position
        }
    ));
}

#[test]
fn writer_admission_keeps_namespace_and_fences() {
    use cma_core_store::agent_log_segments::writer_admission::rules::*;
    use cma_core_store::agent_log_storage::publication_admission::rules::{
        AdmissionKind, GateName, GateProof,
    };

    let worker_key = "pending-worker:v1:example";
    let ordinary =
        admission_plan("example", AdmissionEntry::Ordinary(AdmissionKind::Rollover)).unwrap();
    assert_eq!(
        (
            ordinary.kind,
            ordinary.writer,
            ordinary.permit_existing,
            ordinary.format
        ),
        (AdmissionKind::Rollover, GateName::Segments, true, 1)
    );
    assert!(matches!(ordinary.recovery, RecoveryFence::Skip));
    let recovery = admission_plan(
        "example",
        AdmissionEntry::Ordinary(AdmissionKind::CapacityRecovery),
    )
    .unwrap();
    assert!(matches!(
        recovery.recovery,
        RecoveryFence::FenceAndStore(GateName::CapacityRecovery)
    ));
    let worker = admission_plan(worker_key, AdmissionEntry::PendingWorker).unwrap();
    assert_eq!(
        (
            worker.kind,
            worker.writer,
            worker.permit_existing,
            worker.format
        ),
        (AdmissionKind::Activation, GateName::Segments, false, 1)
    );
    assert!(matches!(
        worker.recovery,
        RecoveryFence::FenceOnly(GateName::CapacityRecovery)
    ));
    assert!(admission_plan(
        worker_key,
        AdmissionEntry::Ordinary(AdmissionKind::Activation)
    )
    .is_none());
    assert!(admission_plan("pending-worker:v1", AdmissionEntry::PendingWorker).is_none());
    assert!(admission_plan("example", AdmissionEntry::PendingWorker).is_none());

    let lookup = admission_lookup("receipt-id");
    assert_eq!(
        (
            lookup.collection,
            lookup.id_field,
            lookup.id,
            lookup.snapshot
        ),
        ("agent_log_admissions", "_id", "receipt-id", false)
    );
    assert!(matches!(
        existing_admission(&worker, Some(9u8)),
        ExistingAdmission::Conflict
    ));
    assert!(matches!(
        existing_admission::<u8>(&worker, None),
        ExistingAdmission::Fence
    ));
    assert!(matches!(
        existing_admission(&ordinary, Some(9u8)),
        ExistingAdmission::Existing(9)
    ));
    let proof = GateProof {
        name: GateName::CapacityRecovery,
        revision: 11,
    };
    assert_eq!(stored_recovery_proof(&worker.recovery, Some(proof)), None);
    assert_eq!(stored_recovery_proof(&ordinary.recovery, Some(proof)), None);
    assert_eq!(
        stored_recovery_proof(&recovery.recovery, Some(proof)),
        Some(proof)
    );
    assert_eq!(signed_admission_position(0, 0), Some((0, 0)));
    assert_eq!(
        signed_admission_position(i64::MAX as u64, 5),
        Some((i64::MAX, 5))
    );
    assert_eq!(signed_admission_position(5, i64::MAX as u64 + 1), None);
    assert_eq!(signed_admission_position(u64::MAX, 5), None);
}

#[test]
fn dormant_metadata_keeps_original_bson_widths() {
    use cma_core_store::agent_log_storage::inactivity::{row_bytes, sequence, validate_tip};
    use layer2_core::sandbox::store::SandboxStoreError;

    let corrupt = SandboxStoreError::Corrupt("invalid legacy Agent inactivity proof".into());
    let mut row = doc! {"document_schema_version": 1_i32, "seq": 7_i32, "bytes": 16_777_216_i64};
    assert_eq!(sequence(&row), Some(7));
    assert_eq!(validate_tip(Some(&row), 7), Ok(()));
    assert_eq!(validate_tip(Some(&row), 8), Err(corrupt.clone()));
    assert_eq!(validate_tip(None, 7), Err(corrupt.clone()));
    assert_eq!(row_bytes(&row, 16_777_216), Ok(16_777_216));

    row.insert("document_schema_version", 1_i64);
    row.insert("seq", i64::MAX);
    assert_eq!(sequence(&row), Some(9_223_372_036_854_775_807));
    assert_eq!(validate_tip(Some(&row), 9_223_372_036_854_775_807), Ok(()));
    row.insert("seq", -1_i64);
    assert_eq!(sequence(&row), None);
    assert_eq!(validate_tip(Some(&row), 0), Err(corrupt.clone()));
    row.insert("seq", 0.0);
    assert_eq!(sequence(&row), None);

    for bytes in [Bson::Int32(1), Bson::Int64(0), Bson::Int64(16_777_217)] {
        row.insert("bytes", bytes);
        assert_eq!(row_bytes(&row, 16_777_216), Err(corrupt.clone()));
    }
    row.insert("seq", 7_i64);
    row.insert("bytes", 1_i64);
    row.insert("document_schema_version", 2_i64);
    assert_eq!(validate_tip(Some(&row), 7), Err(corrupt.clone()));
    assert_eq!(row_bytes(&row, 16_777_216), Err(corrupt));
}

#[path = "agent_log_recovery.rs"]
mod agent_log_recovery;

#[test]
fn legacy_log_digests_preserve_original_fields() {
    use cma_core_store::agent_log_storage::metadata::{hash_raw, history_identity};
    use layer2_core::ids::{AgentId, WorkspaceId, WorktreeId};

    let mut agent = super::retained_decisions::agent();
    agent.id = AgentId("agt_segment_fixture".into());
    agent.creation_key = "segment-fixture".into();
    agent.creation_fingerprint = "d".repeat(64);
    agent.created_at = "2026-11-01T00:00:00Z".into();
    agent.workspace_id = WorkspaceId("wks_segment_fixture".into());
    agent.worktree_id = WorktreeId("wkt_segment_fixture".into());
    assert_eq!(
        history_identity(&agent),
        [
            0x9a, 0xd7, 0x13, 0xdc, 0x60, 0x13, 0xaf, 0x74, 0xe2, 0x5c, 0x10, 0xef, 0x4d, 0x18,
            0x94, 0x5a, 0xc8, 0xd1, 0xee, 0xb5, 0x3f, 0x9d, 0xad, 0xd9, 0xaf, 0x63, 0x45, 0x2c,
            0xf3, 0x32, 0xa1, 0x4a,
        ]
    );

    assert_eq!(
        hash_raw(&[5, 0, 0, 0, 0]),
        [
            0xbd, 0x57, 0x17, 0x47, 0xbb, 0xb6, 0x4f, 0x95, 0x57, 0x48, 0xc9, 0xb0, 0xdb, 0xfa,
            0xbf, 0x18, 0x58, 0x3a, 0x60, 0x07, 0x87, 0x66, 0xe2, 0x8b, 0x95, 0x25, 0xa5, 0xdc,
            0xb8, 0x55, 0xef, 0x1d,
        ]
    );
}

#[path = "agent_log_answer.rs"]
mod agent_log_answer;

#[path = "agent_log_semantic_audit.rs"]
mod agent_log_semantic_audit;

#[test]
fn legacy_scan_limits_respect_original_bounds() {
    use cma_core_store::agent_log_storage::scan_options::{cursor_mode, CursorMode, ScanOptions};

    let original = ScanOptions::new(true, false);
    assert!(original.snapshot);
    assert!(!original.raw_batches);
    assert_eq!(original.limits, (10_128, 69_206_016));
    assert!(matches!(cursor_mode(false), CursorMode::OwnedDocument));
    assert!(matches!(cursor_mode(true), CursorMode::BorrowedBatch));
    let tighter = original.with_limits(1_024, 8_388_608);
    assert!(tighter.snapshot);
    assert!(!tighter.raw_batches);
    assert_eq!(tighter.limits, (1_024, 8_388_608));
    let unchanged = tighter.with_limits(u64::MAX, usize::MAX);
    assert_eq!(unchanged.limits, (1_024, 8_388_608));
}

#[test]
fn cursor_batch_items_keep_the_driver_boundary() {
    use cma_core_store::agent_log_storage::scan::rules::{batch_row, BatchRefusal};

    let row = String::from("original row");
    let borrowed = batch_row::<_, ()>(Ok(Some(&row)));
    assert!(matches!(borrowed, Ok(item) if std::ptr::eq(item, &row)));
    assert!(matches!(
        batch_row::<&String, ()>(Ok(None)),
        Err(BatchRefusal::NotADocument)
    ));
    assert!(matches!(
        batch_row::<&String, _>(Err("driver error")),
        Err(BatchRefusal::Undecodable("driver error"))
    ));
}

#[test]
fn legacy_audit_quarantine_admission_keeps_original_failure_classes() {
    use cma_core_store::{
        agent_log_segments::TransactionLogError,
        agent_log_storage::complete_scan::{
            quarantine_for,
            rules::{AuditStage, IntegrityFailurePolicy},
        },
    };
    use layer2_core::sandbox::store::SandboxStoreError;

    for (error, prefix, structural) in [
        (
            SandboxStoreError::Corrupt("damaged row".into()).into(),
            true,
            true,
        ),
        (SandboxStoreError::SequenceConflict.into(), false, true),
        (
            SandboxStoreError::AgentLogCapacityExceeded.into(),
            false,
            true,
        ),
        (SandboxStoreError::NotFound.into(), false, false),
        (
            TransactionLogError::Driver(mongodb::error::Error::custom("driver refusal")),
            false,
            false,
        ),
    ] {
        assert_eq!(
            quarantine_for(
                &error,
                IntegrityFailurePolicy::Quarantine,
                AuditStage::TrustedPrefix,
            ),
            prefix
        );
        assert_eq!(
            quarantine_for(
                &error,
                IntegrityFailurePolicy::Quarantine,
                AuditStage::Structural {
                    visitor_failed: false
                },
            ),
            structural
        );
        assert!(!quarantine_for(
            &error,
            IntegrityFailurePolicy::Quarantine,
            AuditStage::Structural {
                visitor_failed: true
            },
        ));
        assert!(!quarantine_for(
            &error,
            IntegrityFailurePolicy::ReportOnly,
            AuditStage::TrustedPrefix,
        ));
        assert!(!quarantine_for(
            &error,
            IntegrityFailurePolicy::ReportOnly,
            AuditStage::Structural {
                visitor_failed: false
            },
        ));
    }
}
