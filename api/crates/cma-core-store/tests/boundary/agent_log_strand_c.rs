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
    use cma_core_store::{
        agent_log_reader_rules::captured_point_request_allowed,
        agent_log_storage::captured_points_filter,
    };

    assert!(captured_point_request_allowed(&[1, 4, 7], 7));
    assert!(captured_point_request_allowed(&[7], 7));
    for points in [&[][..], &[0][..], &[8][..], &[7, 7][..], &[7, 6][..]] {
        assert!(!captured_point_request_allowed(points, 7));
    }
    let points: Vec<_> = (1..=33).collect();
    assert!(captured_point_request_allowed(&points[..32], 33));
    assert!(!captured_point_request_allowed(&points, 33));
    assert_eq!(
        captured_points_filter("agt", &[1, 4, 7]),
        doc! { "agent_id": "agt", "seq": { "$in": [1_i64, 4_i64, 7_i64] } },
    );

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
        bounded_read_bytes, classify_current_publication_witness, publication_witness_count,
        publication_witness_is_older, CurrentPublicationWitness,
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

    assert_eq!(
        classify_current_publication_witness(None, 8),
        CurrentPublicationWitness::Select
    );
    assert_eq!(
        classify_current_publication_witness(Some(8), 7),
        CurrentPublicationWitness::KeepFirst
    );
    for revision in [8, 9] {
        assert_eq!(
            classify_current_publication_witness(Some(8), revision),
            CurrentPublicationWitness::Refuse
        );
    }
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
        agent_log_reader_rules::{
            active_tail_complete, charge_segment_row, creation_lineage, segmented_append_sequence,
            source_row, SourceRow,
        },
        agent_log_storage::active_tail_source_filter,
    };

    assert_eq!(
        active_tail_source_filter("agt", 7, 9),
        doc! {"agent_id": "agt", "seq": {"$gte": 7_i64, "$lte": 9_i64}},
    );
    assert_eq!(source_row(true, Some(7), 7, 9, false), SourceRow::Accepted);
    assert_eq!(
        source_row(false, Some(7), 7, 9, false),
        SourceRow::SequenceConflict
    );
    assert_eq!(
        source_row(true, Some(7), 7, 9, true),
        SourceRow::InvalidCreation
    );
    assert!(creation_lineage(
        1,
        "workspace",
        "worktree",
        "workspace",
        "worktree"
    ));
    assert!(!creation_lineage(
        1,
        "workspace",
        "other",
        "workspace",
        "worktree"
    ));
    assert_eq!(charge_segment_row(57, 43, 100), Some(100));
    assert_eq!(charge_segment_row(57, 44, 100), None);
    assert_eq!(segmented_append_sequence(9, 0, i64::MAX), Some(10));
    assert_eq!(segmented_append_sequence(i64::MAX, 0, i64::MAX), None);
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
        agent_log_segments::{Head, MIGRATION, READER},
        agent_log_storage::{
            active_proof_filter,
            active_proof_record::{decode_optional, ActiveProof},
            ACTIVE_PROOFS,
        },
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

    let head = Head {
        agent_id: "agt".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 8,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 2,
        active_count: 2,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 2,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 2,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    use mongodb::bson::{spec::BinarySubtype, Binary};
    let leaves = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 64],
    };
    let record = ActiveProof::new(&head, 10, leaves.clone()).unwrap();
    let (filter, wire) = record.write_spec().unwrap();
    assert_eq!(filter, active_proof_filter("agt", &head.incarnation, 8, 10));
    assert_eq!(wire.get_i64("format_version").unwrap(), 1);
    assert_eq!(wire.get_i64("agent_revision").unwrap(), 10);
    assert_eq!(wire.get_binary_generic("proof_sha256").unwrap().len(), 32);
    assert_eq!(
        decode_optional(Some(wire.clone()), &head, 10).unwrap(),
        Some(leaves.clone())
    );
    assert_eq!(
        decode_optional(Some(wire.clone()), &head, 11).unwrap(),
        None
    );
    assert!(decode_optional(Some(wire.clone()), &head, 9).is_err());
    for (name, invalid) in [
        ("_id", Bson::String("other".into())),
        ("format_version", Bson::Int64(2)),
        ("agent_revision", Bson::Int64(0)),
        (
            "leaves",
            Bson::Binary(Binary {
                subtype: BinarySubtype::Uuid,
                bytes: vec![7; 64],
            }),
        ),
        (
            "leaves",
            Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: vec![7; 63],
            }),
        ),
        (
            "proof_sha256",
            Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: vec![0; 32],
            }),
        ),
    ] {
        let mut bad = wire.clone();
        bad.insert(name, invalid);
        assert!(decode_optional(Some(bad), &head, 10).is_err());
    }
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

    use cma_core_store::agent_log_storage::{
        publication_admission::GateName,
        rollout_policy::{successor_gate, GateRecord, Policy},
        rollout_slots::Slot,
    };

    let fresh = successor_gate(GateName::Segments, 1, Policy::default(), None);
    assert_eq!(
        mongodb::bson::serialize_to_document(&fresh).unwrap(),
        doc! {
            "_id": "agent_log_segments_v1", "format_version": 1_i64,
            "revision": 1_i64, "admission_fence": 0_i64,
            "policy": {"enabled": false, "agents": [], "owners": [], "cohort_seed": "", "basis_points": 0},
            "slots": [],
        },
    );
    let existing = GateRecord {
        admission_fence: i64::MAX,
        slots: vec![Slot {
            holder: "held-admission".into(),
            fingerprint: mongodb::bson::Binary {
                subtype: mongodb::bson::spec::BinarySubtype::Generic,
                bytes: vec![7; 32],
            },
            fence: 17,
            expires_at: mongodb::bson::DateTime::from_millis(1_000),
        }],
        ..fresh
    };
    let changed = successor_gate(GateName::Segments, 2, Policy::default(), Some(&existing));
    assert_eq!(changed.revision, 2);
    assert_eq!(changed.admission_fence, i64::MAX);
    assert_eq!(changed.slots, existing.slots);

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
        preparation_expiry, preparation_permit_matches, preparation_slot_matches,
        select_preparation_slot, PreparationSlotClaim::*, PreparationSlotObservation,
    };

    use cma_core_store::agent_log_storage::{
        publication_admission::{AdmissionKind, GateName},
        rollout_slots::preparation_gate,
    };

    assert_eq!(
        preparation_gate(AdmissionKind::Activation),
        Some(GateName::Segments)
    );
    assert_eq!(
        preparation_gate(AdmissionKind::CapacityRecovery),
        Some(GateName::CapacityRecovery)
    );
    assert_eq!(preparation_gate(AdmissionKind::Rollover), None);
    assert!(preparation_permit_matches(true, ("a", "a"), true));
    assert!(!preparation_permit_matches(false, ("a", "a"), true));
    assert!(!preparation_permit_matches(true, ("a", "b"), true));
    assert!(!preparation_permit_matches(true, ("a", "a"), false));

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
        agent_log_reader_rules::{
            admission_bson_positions, admission_gate_evidence_valid, publication_request_fits,
        },
        agent_log_segments::MAX_SEQUENCE,
        agent_log_storage::publication_admission::{publication_identity, Admission, GateName},
    };
    use mongodb::bson::{spec::BinarySubtype, Binary};

    assert_eq!(publication_identity("é", "inc", "猫"), "2:é:inc:3:猫");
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

    assert_eq!(admission_bson_positions(0, 0), Some((0, 0)));
    assert_eq!(
        admission_bson_positions(i64::MAX as u64, MAX_SEQUENCE as u64),
        Some((i64::MAX, MAX_SEQUENCE))
    );
    assert_eq!(admission_bson_positions(i64::MAX as u64 + 1, 7), None);
    assert_eq!(admission_bson_positions(7, i64::MAX as u64 + 1), None);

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
        agent_log_segments::{Head, MIGRATION, READER},
        agent_log_storage::staged_evidence::{
            bootstrap_head, stage_generation, staged_source_batch_due, Batch,
        },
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

    let source = Head {
        agent_id: "agent".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 23,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 2,
        active_count: 2,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 2,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "legacy".into(),
        projection_through: 2,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let generation = stage_generation("agent", "startup", 7).unwrap();
    assert!(generation.starts_with("writer-7-"));
    assert_eq!(stage_generation("agent", "startup", 7).unwrap(), generation);
    assert_ne!(stage_generation("agent", "startup", 8).unwrap(), generation);
    for fence in [i64::MIN, -1, 0] {
        assert!(matches!(
            stage_generation("agent", "startup", fence),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    let staged = bootstrap_head(&source, generation.clone());
    assert_eq!(
        staged,
        Head {
            revision: 1,
            evidence_generation: generation,
            ..source
        }
    );
    staged.validate().unwrap();
    assert!(!staged_source_batch_due(63));
    assert!(staged_source_batch_due(64));
    assert!(!staged_source_batch_due(65));
    assert!(staged_source_batch_due(128));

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
fn rollout_policy_keeps_exact_cohorts_and_slot_bounds() {
    use cma_core_store::agent_log_storage::{
        publication_admission::GateName,
        rollout_policy::{cohort_bucket, GateRecord, Policy},
        rollout_slots::Slot,
    };
    use mongodb::bson::{self, spec::BinarySubtype, Binary, DateTime};

    let agents: Vec<_> = (0..64).map(|n| format!("agt_{n}")).collect();
    let mut policy = Policy {
        enabled: true,
        agents,
        ..Policy::default()
    };
    assert!(policy.validate_for(GateName::CapacityRecovery).is_ok());
    assert!(policy.selects("agt_0", "owner", "original"));
    assert!(!policy.selects("agt_64", "owner", "original"));
    policy.agents.push("agt_64".into());
    assert!(policy.validate().is_err());
    policy.agents = vec!["agt_0".into(), "agt_0".into()];
    assert!(policy.validate().is_err());
    let default = r#"{"enabled":false,"agents":[],"owners":[],"cohort_seed":"","basis_points":0}"#;
    let padded = format!("{default:49152}");
    assert_eq!(padded.len(), 49_152);
    assert!(Policy::parse(&padded).is_ok());
    assert!(Policy::parse(&(padded + " ")).is_err());
    policy.agents = vec!["é".repeat(256)];
    assert!(policy.validate().is_ok());
    policy.agents = vec!["é".repeat(257)];
    assert!(policy.validate().is_err());

    let incarnation = "0".repeat(64);
    assert_eq!(
        cohort_bucket("fixture-seed", "agt_fixture", &incarnation),
        1920
    );
    let mut policy = Policy {
        enabled: true,
        cohort_seed: "fixture-seed".into(),
        basis_points: 1920,
        ..Policy::default()
    };
    assert!(policy.validate_for(GateName::Segments).is_ok());
    assert!(policy.validate_for(GateName::CapacityRecovery).is_err());
    assert!(!policy.selects("agt_fixture", "owner", &incarnation));
    policy.basis_points += 1;
    assert!(policy.selects("agt_fixture", "owner", &incarnation));
    policy.enabled = false;
    assert!(!policy.selects("agt_fixture", "owner", &incarnation));

    let slot = |holder: &str, fence| Slot {
        holder: holder.to_owned(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![7; 32],
        },
        fence,
        expires_at: DateTime::from_millis(1),
    };
    let mut gate = GateRecord {
        name: GateName::Segments,
        format_version: 1,
        revision: 1,
        admission_fence: 2,
        policy: Policy::default(),
        slots: vec![slot("first", 1), slot("second", 2)],
    };
    let row = bson::serialize_to_document(&gate).unwrap();
    assert_eq!(
        GateRecord::read(GateName::Segments, row.clone()).unwrap(),
        gate
    );
    assert!(GateRecord::read(GateName::CapacityRecovery, row).is_err());
    gate.name = GateName::CapacityRecovery;
    assert!(GateRecord::read(gate.name, bson::serialize_to_document(&gate).unwrap()).is_err());
    let second = gate.slots.pop().unwrap();
    assert!(GateRecord::read(gate.name, bson::serialize_to_document(&gate).unwrap()).is_ok());
    gate.name = GateName::Segments;
    gate.slots.push(second);
    gate.slots[1] = slot("first", 2);
    assert!(GateRecord::read(
        GateName::Segments,
        bson::serialize_to_document(&gate).unwrap()
    )
    .is_err());
    gate.slots[1] = slot("second", 1);
    assert!(GateRecord::read(
        GateName::Segments,
        bson::serialize_to_document(&gate).unwrap()
    )
    .is_err());
    gate.slots[1] = slot("second", 3);
    assert!(GateRecord::read(
        GateName::Segments,
        bson::serialize_to_document(&gate).unwrap()
    )
    .is_err());
    gate.slots[1] = slot("second", 2);
    gate.slots[1].expires_at = DateTime::from_millis(0);
    assert!(GateRecord::read(
        GateName::Segments,
        bson::serialize_to_document(&gate).unwrap()
    )
    .is_err());
}

#[test]
fn publication_receipt_keeps_legacy_format_and_bounded_head() {
    use cma_core_store::{
        agent_log_reader_rules::{
            publication_first_sequence, publication_request_matches, publication_source_matches,
        },
        agent_log_storage::publication_receipt::Publication,
    };
    use mongodb::bson::{self, spec::BinarySubtype, Binary};

    let fingerprint = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 32],
    };
    let incarnation = "a".repeat(64);
    let mut row = doc! {
        "_id": format!("3:agt:{incarnation}:3:key"),
        "format_version": 1_i64,
        "agent_id": "agt",
        "incarnation": &incarnation,
        "publication_key": "key",
        "fingerprint": fingerprint.clone(),
        "appended_at": "2026-01-01T00:00:00Z",
        "expected_revision": 7_i64,
        "expected_seq": 5_i64,
        "first_seq": 6_i64,
        "last_seq": 5_i64,
        "result_revision": 7_i64,
        "head_revision": 1_i64,
        "active_ordinal": 0_i64,
        "previous_seal": Bson::Null,
        "result_digest": fingerprint.clone(),
    };
    let decoded = Publication::read(row.clone()).unwrap();
    assert_eq!(bson::serialize_to_document(&decoded).unwrap(), row);
    row.insert("agent_digest", Bson::Null);
    assert!(Publication::read(row.clone()).is_err());
    row.insert("agent_digest", fingerprint.clone());
    assert!(Publication::read(row.clone()).is_err());
    row.insert("format_version", 2_i64);
    assert!(Publication::read(row.clone()).is_ok());
    row.insert("agent_digest", Bson::Null);
    assert!(Publication::read(row.clone()).is_err());
    row.remove("agent_digest");
    assert!(Publication::read(row.clone()).is_err());
    row.insert("agent_digest", fingerprint.clone());
    row.insert("last_seq", 69_i64);
    assert!(Publication::read(row.clone()).is_ok());
    row.insert("last_seq", 70_i64);
    assert!(Publication::read(row.clone()).is_err());
    row.insert("last_seq", 69_i64);
    row.insert("active_ordinal", 1_i64);
    assert!(Publication::read(row.clone()).is_err());
    row.insert("previous_seal", fingerprint);
    assert!(Publication::read(row.clone()).is_ok());
    row.insert("incarnation", "A".repeat(64));
    row.insert("_id", format!("3:agt:{}:3:key", "A".repeat(64)));
    assert!(Publication::read(row).is_err());

    assert_eq!(publication_first_sequence(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(publication_first_sequence(i64::MAX), None);
    let request = ("agt", "creation", "key", "2026-01-01T00:00:00Z");
    assert!(publication_request_matches(request, request, true));
    assert!(!publication_request_matches(request, request, false));
    assert!(!publication_request_matches(
        request,
        ("agt", "creation", "key", "2026-01-01T00:00:01Z"),
        true
    ));
    assert!(publication_source_matches(
        ("agt", "creation"),
        ("agt", "creation"),
        ("agt", "creation", 5),
        5
    ));
    assert!(!publication_source_matches(
        ("agt", "creation"),
        ("agt", "foreign"),
        ("agt", "creation", 5),
        5
    ));
}

#[test]
fn publication_readback_requires_exact_receipt_and_covering_head() {
    use cma_core_store::agent_log_reader_rules::{
        publication_head_covers, publication_is_single_row, publication_predecessor,
        publication_result_matches, publication_row_matches, publication_seal_matches,
        retained_publication_span, PublicationCoverage,
    };

    let receipt = PublicationCoverage {
        agent_revision: 8,
        head_revision: 3,
        last_seq: 12,
        active_ordinal: 0,
    };
    let mut head = PublicationCoverage {
        agent_revision: 9,
        head_revision: 4,
        last_seq: 13,
        active_ordinal: 1,
    };
    assert!(publication_head_covers(&receipt, &receipt, true, true));
    assert!(!publication_head_covers(&receipt, &receipt, true, false));
    assert!(publication_head_covers(&receipt, &head, true, false));
    assert!(!publication_head_covers(&receipt, &head, false, true));
    head.head_revision = 3;
    assert!(!publication_head_covers(&receipt, &head, true, true));
    head.last_seq = 12;
    head.agent_revision = 7;
    assert!(!publication_head_covers(&receipt, &head, true, true));

    assert_eq!(publication_predecessor(-1), None);
    assert_eq!(publication_predecessor(0), None);
    assert_eq!(publication_predecessor(1), Some(0));
    assert_eq!(publication_predecessor(i64::MAX), Some(i64::MAX - 1));
    let expected = ("agent", "original", 1, 7);
    assert!(publication_seal_matches(
        ("agent", "original", 1, 6),
        expected,
        true
    ));
    assert!(publication_seal_matches(expected, expected, true));
    assert!(!publication_seal_matches(
        ("agent", "original", 1, 8),
        expected,
        true
    ));
    assert!(!publication_seal_matches(
        ("agent", "other", 1, 7),
        expected,
        true
    ));
    assert!(!publication_seal_matches(expected, expected, false));

    assert!(publication_result_matches((7, 7), (8, 8), 8, 0, true));
    assert!(publication_result_matches((7, 7), (8, 8), 7, 1, true));
    assert!(!publication_result_matches((7, 7), (8, 8), 7, 0, true));
    assert!(!publication_result_matches((7, 7), (8, 8), 7, 1, false));
    assert!(!publication_result_matches((7, 8), (8, 8), 7, 1, true));
    assert!(publication_row_matches(8, 0, 8, true));
    assert!(publication_row_matches(8, 2, 10, true));
    assert!(!publication_row_matches(8, 2, 9, true));
    assert!(!publication_row_matches(8, 2, 10, false));
    assert!(!publication_row_matches(
        i64::MAX,
        1,
        i64::MAX as u64 + 1,
        true
    ));
    assert!(publication_is_single_row(10, 11, 11));
    assert!(!publication_is_single_row(10, 11, 10));
    assert!(!publication_is_single_row(10, 11, 12));
    assert!(!publication_is_single_row(10, 10, 11));
    assert!(!publication_is_single_row(10, 12, 12));

    assert_eq!(retained_publication_span(7, 7), Some((0, 1)));
    assert_eq!(retained_publication_span(7, 9), Some((2, 2)));
    assert_eq!(retained_publication_span(7, 6), None);
    assert_eq!(retained_publication_span(0, 65_535), Some((65_535, 65_535)));
    assert_eq!(retained_publication_span(0, 65_536), None);
    assert_eq!(retained_publication_span(i64::MIN, i64::MAX), None);
}

#[test]
fn publication_planning_respects_rollover_order_and_checked_positions() {
    use cma_core_store::agent_log_reader_rules::{
        advance_publication_position, choose_rollover, fits_capacity, publication_seal_successor,
        rollover_source_matches, PublicationHeadValues, PublicationPositionDecision,
        RolloverDecision, RolloverFacts, RolloverPermission, SourceFormat,
    };

    let mut facts = RolloverFacts {
        source: SourceFormat::Legacy,
        permission: RolloverPermission::Closed,
        whole_fits: false,
        legacy_full: true,
        active_fits: false,
        batch_empty: false,
        active_empty: false,
        terminal: false,
    };
    let check = |facts: &RolloverFacts| choose_rollover(*facts);
    assert_eq!(check(&facts), RolloverDecision::Closed);
    facts.permission = RolloverPermission::Normal;
    assert_eq!(check(&facts), RolloverDecision::Capacity);
    facts.whole_fits = true;
    assert_eq!(check(&facts), RolloverDecision::Seal);
    facts.permission = RolloverPermission::LegacyRecovery;
    assert_eq!(check(&facts), RolloverDecision::Corrupt);
    facts.batch_empty = true;
    assert_eq!(check(&facts), RolloverDecision::Seal);
    facts.active_empty = true;
    assert_eq!(check(&facts), RolloverDecision::Capacity);
    facts.source = SourceFormat::Segmented;
    facts.permission = RolloverPermission::Normal;
    facts.active_empty = false;
    facts.batch_empty = false;
    facts.terminal = true;
    assert_eq!(check(&facts), RolloverDecision::Capacity);
    facts.terminal = false;
    assert_eq!(check(&facts), RolloverDecision::Seal);
    facts.active_fits = true;
    assert_eq!(check(&facts), RolloverDecision::Keep);

    assert!(rollover_source_matches(
        SourceFormat::Legacy,
        RolloverPermission::LegacyRecovery,
        0
    ));
    assert!(rollover_source_matches(
        SourceFormat::Segmented,
        RolloverPermission::SegmentedRecovery,
        4
    ));
    assert!(!rollover_source_matches(
        SourceFormat::Legacy,
        RolloverPermission::SegmentedRecovery,
        0
    ));
    assert!(!rollover_source_matches(
        SourceFormat::Legacy,
        RolloverPermission::Normal,
        1
    ));
    assert!(!rollover_source_matches(
        SourceFormat::Segmented,
        RolloverPermission::LegacyRecovery,
        0
    ));

    assert!(fits_capacity((9, 90), (1, 10), (10, 100)));
    assert!(!fits_capacity((9, 90), (2, 10), (10, 100)));
    assert!(!fits_capacity((9, 90), (1, 11), (10, 100)));
    assert!(!fits_capacity((i64::MAX, 0), (1, 0), (i64::MAX, 100)));

    let mut current = PublicationHeadValues {
        revision: 3,
        last_seq: 7,
        active_count: 2,
        active_bytes: 10,
        lifetime_bytes: 100,
    };
    let result = advance_publication_position(&current, SourceFormat::Segmented, (1, 4), 8);
    let PublicationPositionDecision::Advance(next) = result else {
        panic!("expected publication advance");
    };
    assert_eq!(
        (
            next.revision,
            next.last_seq,
            next.active_count,
            next.active_bytes,
            next.lifetime_bytes
        ),
        (4, 8, 3, 14, 104)
    );
    assert!(matches!(
        advance_publication_position(&current, SourceFormat::Segmented, (2, 4), 8),
        PublicationPositionDecision::Sequence
    ));
    current.revision = i64::MAX;
    assert!(matches!(
        advance_publication_position(&current, SourceFormat::Segmented, (2, 4), 8),
        PublicationPositionDecision::Corrupt
    ));
    assert_eq!(publication_seal_successor(3, 25), Some((4, 26)));
    assert_eq!(publication_seal_successor(i64::MAX, 25), None);
    assert_eq!(publication_seal_successor(3, i64::MAX), None);
}

#[test]
fn publication_fields_keep_canonical_authority_and_exact_sequence() {
    use cma_core_store::agent_log_reader_rules::{
        publication_field_allowed, publication_sequence, PublicationSequenceField,
    };

    for key in [
        "title",
        "checkpoint.updated_at",
        "agent_log",
        "agent_logging",
        "é",
    ] {
        assert!(publication_field_allowed(key, false), "{key}");
    }
    for key in [
        "_id",
        "document_schema_version",
        "$set",
        "agent_log_",
        "agent_log_head.revision",
    ] {
        assert!(!publication_field_allowed(key, false), "{key}");
    }
    assert!(!publication_field_allowed("record.status", true));

    assert_eq!(
        publication_sequence(7, PublicationSequenceField::Missing),
        Some(7)
    );
    assert_eq!(
        publication_sequence(7, PublicationSequenceField::Int64(7)),
        Some(7)
    );
    assert_eq!(
        publication_sequence(7, PublicationSequenceField::Int64(6)),
        None
    );
    assert_eq!(
        publication_sequence(7, PublicationSequenceField::Other),
        None
    );
    assert_eq!(
        publication_sequence(i64::MAX as u64, PublicationSequenceField::Missing),
        Some(i64::MAX)
    );
    assert_eq!(
        publication_sequence(i64::MAX as u64 + 1, PublicationSequenceField::Missing),
        None
    );
}

#[test]
fn projection_binding_rejects_foreign_generation_or_progress() {
    use cma_core_store::{
        agent_log_reader_rules::{retained_projection_matches, ProjectionBinding},
        agent_log_storage::publication_projection::Projection,
    };
    use layer2_core::sandbox::AgentLogProjectionState;
    use mongodb::bson;

    let capture = ProjectionBinding {
        agent_id: "agent",
        incarnation: "incarnation",
        evidence_generation: "evidence",
        through: 7,
        revision: 2,
    };
    let mut row = ProjectionBinding { ..capture };
    assert!(retained_projection_matches(1, &row, &capture, 7));
    assert!(!retained_projection_matches(2, &row, &capture, 7));
    assert!(!retained_projection_matches(1, &row, &capture, 6));
    row.evidence_generation = "new-evidence";
    assert!(!retained_projection_matches(1, &row, &capture, 7));
    row.evidence_generation = capture.evidence_generation;
    row.incarnation = "old-incarnation";
    assert!(!retained_projection_matches(1, &row, &capture, 7));
    row.incarnation = capture.incarnation;
    row.revision += 1;
    assert!(!retained_projection_matches(1, &row, &capture, 7));
    row.revision = capture.revision;
    row.through += 1;
    assert!(!retained_projection_matches(1, &row, &capture, 7));
    row.through = -1;
    let negative = ProjectionBinding { ..row };
    assert!(!retained_projection_matches(1, &row, &negative, u64::MAX));

    let mut record = AgentLogProjectionState::default();
    record.through_seq = 7;
    let mut document = doc! {
        "_id": "agent", "format_version": 1_i32,
        "incarnation": "incarnation", "evidence_generation": "evidence",
        "through_seq": 7_i64, "head_revision": 2_i64,
        "record": bson::serialize_to_document(&record).unwrap(),
    };
    let decoded = Projection::read(document.clone()).unwrap();
    assert_eq!(decoded.agent_id, capture.agent_id);
    assert_eq!(decoded.through_seq, capture.through);
    assert_eq!(decoded.record, record);
    document.insert("unknown", false);
    assert!(Projection::read(document).is_err());
}

#[test]
fn projection_evidence_binds_exact_identity_and_bounded_progress() {
    use cma_core_store::{
        agent_log_segments::Head,
        agent_log_storage::publication_evidence::{identity, Evidence},
    };

    let head = Head {
        agent_id: "agt_é".into(),
        format_version: 1,
        incarnation: "original".into(),
        revision: 2,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 7,
        active_count: 7,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 7,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "gen_é".into(),
        projection_through: 7,
        migration_id: "migration".into(),
        required_reader: "reader".into(),
    };
    let id = "6:agt_é:original:6:gen_é:approval:2:é";
    assert_eq!(identity(&head, "approval", "é"), id);
    let original = doc! {
        "_id": id, "format_version": 1_i64, "agent_id": &head.agent_id,
        "incarnation": &head.incarnation, "evidence_generation": &head.evidence_generation,
        "kind": "approval", "entity_key": "é", "through_seq": 3_i64, "head_revision": 1_i64,
        "record": { "type": "approval", "approval_id": "é",
            "request_sequence": Bson::Null, "turn_sequence": Bson::Null, "epoch": 0_i64 },
    };
    let accepted = Evidence::read(&head, "approval", "é", original.clone()).unwrap();
    assert_eq!((accepted.through_seq, accepted.head_revision), (3, 1));
    let mut exact = original.clone();
    exact.insert("through_seq", 7_i64);
    exact.insert("head_revision", 2_i64);
    assert!(Evidence::read(&head, "approval", "é", exact).is_ok());
    for (key, value) in [
        ("_id", Bson::String("alias".into())),
        ("through_seq", Bson::Int64(0)),
        ("through_seq", Bson::Int64(8)),
        ("head_revision", Bson::Int64(3)),
        ("evidence_generation", Bson::String("other".into())),
        ("turn_sequence", Bson::Null),
    ] {
        let mut damaged = original.clone();
        damaged.insert(key, value);
        assert!(
            Evidence::read(&head, "approval", "é", damaged).is_err(),
            "{key}"
        );
    }
    assert!(Evidence::read(&head, "approval", "other", original).is_err());
}

#[test]
fn tool_evidence_preserves_source_position_and_key() {
    use cma_core_store::{
        agent_log_segments::MAX_SEQUENCE,
        agent_log_storage::publication_output::{tool_key, tool_valid},
    };
    use layer2_core::sandbox::agent_output_index::AgentToolOutputState;

    let mut tool = AgentToolOutputState {
        call_id: "é:call".into(),
        turn_sequence: 3,
        item_ordinal: 1,
        start_sequence: 5,
        output_sequence: Some(7),
        terminal_sequence: Some(5),
    };
    assert_eq!(tool_key(tool.turn_sequence, &tool.call_id), "3:7:é:call");
    assert!(tool_valid(&tool, 7));
    assert!(!tool_valid(&tool, 6));
    assert!(tool_valid(&tool, MAX_SEQUENCE as u64));
    assert!(!tool_valid(&tool, MAX_SEQUENCE as u64 + 1));
    tool.output_sequence = Some(5);
    assert!(!tool_valid(&tool, 7));
    tool.output_sequence = None;
    tool.terminal_sequence = Some(4);
    assert!(!tool_valid(&tool, 7));
    tool.terminal_sequence = None;
    tool.item_ordinal = 2;
    assert!(!tool_valid(&tool, 7));
    tool.item_ordinal = 0;
    assert!(tool_valid(&tool, 5));
}

#[test]
fn projection_payloads_require_bounded_original_positions() {
    use cma_core_store::agent_log_storage::publication_evidence::{Evidence, EvidenceRecord};
    use layer2_core::sandbox::AgentTranscriptRole;

    let mut row = Evidence {
        id: "retained".into(),
        format_version: 1,
        agent_id: "agent".into(),
        incarnation: "incarnation".into(),
        evidence_generation: "evidence".into(),
        kind: "message".into(),
        entity_key: "3".into(),
        through_seq: 4,
        head_revision: 2,
        record: EvidenceRecord::Message {
            sequence: 3,
            turn_sequence: 3,
            role: AgentTranscriptRole::Owner,
        },
        turn_sequence: None,
        change_ordinal: None,
    };
    assert!(row.validate_non_output(4).is_ok());
    row.record = EvidenceRecord::Message {
        sequence: 3,
        turn_sequence: 3,
        role: AgentTranscriptRole::Agent,
    };
    assert!(row.validate_non_output(4).is_err());

    row.kind = "queued".into();
    row.record = EvidenceRecord::Queued {
        sequence: 3,
        consumed_by: Some(4),
    };
    assert!(row.validate_non_output(4).is_ok());
    assert!(row.validate_non_output(3).is_err());
    row.record = EvidenceRecord::Queued {
        sequence: 3,
        consumed_by: Some(3),
    };
    assert!(row.validate_non_output(4).is_err());

    row.kind = "approval".into();
    row.entity_key = "approval-key".into();
    row.record = EvidenceRecord::Approval {
        approval_id: "approval-key".into(),
        request_sequence: Some(4),
        turn_sequence: Some(1),
        epoch: 0,
    };
    assert!(row.validate_non_output(4).is_ok());
    assert!(row.validate_non_output(3).is_err());
    row.record = EvidenceRecord::Approval {
        approval_id: "approval-key".into(),
        request_sequence: Some(4),
        turn_sequence: None,
        epoch: 4,
    };
    assert!(row.validate_non_output(4).is_err());

    row.kind = "operation".into();
    row.entity_key = "4".into();
    row.record = EvidenceRecord::Operation {
        operation_sequence: 4,
        sequence: 4,
    };
    assert!(row.validate_non_output(4).is_ok());
    row.record = EvidenceRecord::Operation {
        operation_sequence: 4,
        sequence: 3,
    };
    assert!(row.validate_non_output(4).is_err());
}

#[test]
fn projection_delta_requires_exact_source_and_budget() {
    use cma_core_store::{
        agent_log_reader_rules::{
            projection_head_identity_matches, projection_revision_matches, projection_span_matches,
            SourceFormat,
        },
        agent_log_segments::Head,
        agent_log_storage::{
            publication_plan::ensure_append_batch_size,
            publication_projection::build_projection_delta,
        },
    };
    use layer2_core::sandbox::{store::SandboxStoreError, AgentLogProjectionState};
    use mongodb::bson;
    use std::collections::BTreeMap;

    assert!(ensure_append_batch_size(0).is_ok());
    assert!(ensure_append_batch_size(64).is_ok());
    assert_eq!(
        ensure_append_batch_size(65),
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
    let retained = ("agent", "incarnation", "generation");
    assert!(projection_head_identity_matches(retained, retained));
    for foreign in [
        ("other", retained.1, retained.2),
        (retained.0, "other", retained.2),
        (retained.0, retained.1, "other"),
    ] {
        assert!(!projection_head_identity_matches(retained, foreign));
    }

    assert!(projection_revision_matches(SourceFormat::Legacy, 0, 7, 1));
    assert!(!projection_revision_matches(SourceFormat::Legacy, 1, 7, 1));
    assert!(projection_revision_matches(
        SourceFormat::Segmented,
        0,
        7,
        8
    ));
    assert!(!projection_revision_matches(
        SourceFormat::Segmented,
        0,
        i64::MAX,
        i64::MIN
    ));
    assert!(projection_span_matches(4, 7, 4, 7, 3));
    assert!(projection_span_matches(4, 4, 4, 4, 0));
    assert!(!projection_span_matches(4, 7, 4, 6, 3));
    assert!(!projection_span_matches(-1, 0, u64::MAX, 0, 1));

    let before = Head {
        agent_id: "agent".into(),
        format_version: 1,
        incarnation: "original".into(),
        revision: 7,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 4,
        active_count: 4,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 4,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 4,
        migration_id: "migration".into(),
        required_reader: "reader".into(),
    };
    let mut after = before.clone();
    after.revision = 8;
    after.last_seq = 7;
    let encode = |rows| {
        let mut state = AgentLogProjectionState::default();
        state.through_seq = 7;
        build_projection_delta(&before, &after, state, rows)
    };
    let size = bson::serialize_to_vec(&doc! {"payload": ""}).unwrap().len();
    let fits = doc! {"payload": "x".repeat(256 * 1024 - size)};
    let exceeds = doc! {"payload": "x".repeat(256 * 1024 - size + 1)};
    let ordered = encode(BTreeMap::from([
        ("z".into(), fits.clone()),
        ("a".into(), doc! {"payload": "first"}),
    ]))
    .unwrap();
    assert_eq!(
        (ordered.expected_revision, ordered.expected_through),
        (7, 4)
    );
    assert_eq!(ordered.projection.get_i64("head_revision").unwrap(), 8);
    assert_eq!(ordered.evidence, vec![doc! {"payload": "first"}, fits]);
    assert!(encode(BTreeMap::from([("oversize".into(), exceeds)])).is_err());

    let mut evidence: BTreeMap<_, _> = (0..320).map(|index| (index.to_string(), doc! {})).collect();
    assert_eq!(encode(evidence.clone()).unwrap().evidence.len(), 320);
    evidence.insert("one-too-many".into(), doc! {});
    assert!(encode(evidence).is_err());
}

#[test]
fn output_evidence_requires_exact_seek_fields_and_source() {
    use cma_core_store::{
        agent_log_reader_rules::{output_change_window, output_seek_matches},
        agent_log_segments::Head,
        agent_log_storage::{
            publication_evidence::{Evidence, EvidenceRecord},
            publication_output,
        },
    };
    use layer2_core::sandbox::agent_output_index::{AgentOutputChange, AgentOutputTotals};

    let head = Head {
        agent_id: "agent".into(),
        format_version: 1,
        incarnation: "original".into(),
        revision: 2,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 7,
        active_count: 7,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 7,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 7,
        migration_id: "migration".into(),
        required_reader: "reader".into(),
    };
    let record = EvidenceRecord::OutputChange {
        change: AgentOutputChange {
            turn_sequence: 3,
            ordinal: 0,
            source_sequence: 7,
            item_ordinal: 0,
            message_ordinal: Some(0),
            before: AgentOutputTotals::default(),
            after: AgentOutputTotals {
                items: 1,
                messages: 1,
                nonempty_messages: 1,
                ..AgentOutputTotals::default()
            },
            tool: None,
        },
    };
    assert_eq!(output_change_window(3, 7), Some((6, 4)));
    assert_eq!(output_change_window(3, 3), None);
    let mut invalid = record.clone();
    if let EvidenceRecord::OutputChange { change } = &mut invalid {
        change.after.items += 1;
    }
    assert!(publication_output::document(&head, invalid).is_err());
    let original = publication_output::document(&head, record).unwrap();
    assert_eq!(original.get("turn_sequence"), Some(&Bson::Int64(3)));
    assert_eq!(original.get("change_ordinal"), Some(&Bson::Int64(0)));
    let evidence = Evidence::read(&head, "output_change", "3:0", original.clone()).unwrap();
    assert!(publication_output::validate(&evidence, 7).unwrap());
    assert!(publication_output::validate(&evidence, 6).is_err());
    let mut wrong_seek = original.clone();
    wrong_seek.insert("change_ordinal", 2_i64);
    let evidence = Evidence::read(&head, "output_change", "3:0", wrong_seek).unwrap();
    assert!(publication_output::validate(&evidence, 7).is_err());
    let mut wrong_type = original;
    wrong_type.insert("turn_sequence", 3_i32);
    assert!(Evidence::read(&head, "output_change", "3:0", wrong_type).is_err());
    assert!(output_seek_matches(u64::MAX, 1, None, Some(1), 7, 7));
}

#[test]
fn output_change_uses_existing_item_and_bounded_ordinal() {
    use cma_core_store::agent_log_reader_rules::output_change_ordinal_matches;

    assert!(output_change_ordinal_matches(3, 1, 8, 3, 1, 2, 2));
    assert!(output_change_ordinal_matches(6, 1, 8, 3, 1, 2, 2));
    assert!(!output_change_ordinal_matches(2, 1, 8, 3, 1, 2, 2));
    assert!(!output_change_ordinal_matches(7, 1, 8, 3, 1, 2, 2));
    assert!(!output_change_ordinal_matches(6, 1, 6, 3, 1, 2, 2));
    assert!(!output_change_ordinal_matches(6, 2, 8, 3, 1, 2, 2));
    assert!(output_change_ordinal_matches(
        u64::MAX - 1,
        0,
        u64::MAX,
        u64::MAX - 1,
        u64::MAX,
        u64::MAX,
        1
    ));
}

#[test]
fn tool_change_preserves_original_item_and_counts() {
    use cma_core_store::agent_log_reader_rules::{
        output_tool_counters_match, output_tool_item_matches,
    };

    assert!(output_tool_item_matches(true, false, true, false, 3, 3));
    assert!(output_tool_item_matches(true, true, true, false, 3, 3));
    assert!(output_tool_item_matches(false, true, false, true, 2, 3));
    assert!(!output_tool_item_matches(false, false, true, false, 2, 3));
    assert!(!output_tool_item_matches(true, false, false, false, 3, 3));
    assert!(!output_tool_item_matches(true, false, true, true, 3, 3));
    assert!(!output_tool_item_matches(false, true, true, false, 3, 3));

    assert!(output_tool_counters_match(
        true,
        false,
        (3, 2, 1),
        (4, 3, 1)
    ));
    assert!(output_tool_counters_match(
        false,
        true,
        (3, 2, 1),
        (3, 2, 2)
    ));
    assert!(output_tool_counters_match(true, true, (3, 2, 1), (4, 3, 2)));
    assert!(output_tool_counters_match(
        false,
        false,
        (3, 2, 1),
        (3, 2, 1)
    ));
    assert!(!output_tool_counters_match(
        true,
        true,
        (3, 2, 1),
        (4, 3, 1)
    ));
    assert!(!output_tool_counters_match(
        true,
        false,
        (u64::MAX, 2, 1),
        (0, 3, 1)
    ));
}

#[test]
fn non_output_evidence_roundtrips_without_seek_fields() {
    use cma_core_store::{
        agent_log_segments::Head,
        agent_log_storage::publication_evidence::{plan, read_evidence, EvidenceRecord},
    };
    use layer2_core::sandbox::AgentLogEvidenceChange;

    let head = Head {
        agent_id: "agent".into(),
        format_version: 1,
        incarnation: "original".into(),
        revision: 2,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 7,
        active_count: 7,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 7,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 7,
        migration_id: "migration".into(),
        required_reader: "reader".into(),
    };
    let original = plan(
        &head,
        AgentLogEvidenceChange::Queued {
            sequence: 4,
            consumed_by: Some(5),
        },
    )
    .unwrap();
    assert!(!original.contains_key("turn_sequence"));
    assert!(!original.contains_key("change_ordinal"));
    assert!(matches!(
        read_evidence(&head, "queued", "4", original.clone()).unwrap(),
        EvidenceRecord::Queued {
            sequence: 4,
            consumed_by: Some(5)
        }
    ));
    for field in ["turn_sequence", "change_ordinal"] {
        let mut extra = original.clone();
        extra.insert(field, Bson::Null);
        assert!(read_evidence(&head, "queued", "4", extra).is_err());
    }
    let invalid = plan(
        &head,
        AgentLogEvidenceChange::Queued {
            sequence: 4,
            consumed_by: Some(4),
        },
    )
    .unwrap();
    assert!(read_evidence(&head, "queued", "4", invalid).is_err());
}

#[test]
fn projection_point_filters_keep_exact_identity() {
    use cma_core_store::{
        agent_log_reader_rules::projection_lag_matches,
        agent_log_segments::Head,
        agent_log_storage::{
            publication_evidence::evidence_point_filter,
            publication_projection::projection_point_filter,
        },
    };

    let head = Head {
        agent_id: "agent".into(),
        format_version: 1,
        incarnation: "incarnation".into(),
        revision: 2,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 7,
        active_count: 7,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 7,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 7,
        migration_id: "migration".into(),
        required_reader: "reader".into(),
    };
    assert_eq!(projection_point_filter(&head), doc! {"_id": "agent"});
    let evidence = evidence_point_filter(&head, "queued", "4");
    assert_eq!(
        evidence.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "agent_id",
            "incarnation",
            "evidence_generation",
            "kind",
            "entity_key"
        ]
    );
    assert_eq!(
        evidence,
        doc! {
            "agent_id": "agent", "incarnation": "incarnation",
            "evidence_generation": "generation", "kind": "queued", "entity_key": "4"
        }
    );
    assert!(projection_lag_matches(
        ("agent", "incarnation"),
        ("agent", "incarnation")
    ));
    assert!(!projection_lag_matches(
        ("foreign", "incarnation"),
        ("agent", "incarnation")
    ));
    assert!(!projection_lag_matches(
        ("agent", "foreign"),
        ("agent", "incarnation")
    ));
}

#[test]
fn output_planner_preserves_immutable_rows_and_limits() {
    use cma_core_store::agent_log_reader_rules::{
        output_original_row_allowed, output_planner_fits,
    };

    assert!(output_original_row_allowed(
        "output_change",
        false,
        Some(8),
        7
    ));
    assert!(!output_original_row_allowed("output_change", true, None, 7));
    assert!(output_original_row_allowed("turn_output", true, Some(7), 7));
    assert!(!output_original_row_allowed(
        "turn_output",
        true,
        Some(8),
        7
    ));
    assert!(output_original_row_allowed(
        "turn_output",
        false,
        Some(8),
        7
    ));
    assert!(output_original_row_allowed("tool_output", true, Some(8), 7));
    assert!(output_original_row_allowed("turn_output", true, None, 7));
    assert!(output_planner_fits(0, 0));
    assert!(output_planner_fits(192, 193));
    assert!(!output_planner_fits(193, 193));
    assert!(!output_planner_fits(192, 194));
    assert!(!output_planner_fits(usize::MAX, usize::MAX));
}

#[test]
fn evidence_writes_require_original_queued_source_and_turn() {
    use cma_core_store::agent_log_reader_rules::{
        turn_evidence_write_allowed, unconsumed_queued_source, TurnEvidenceObservation,
    };

    assert!(unconsumed_queued_source(7, Some((7, None))));
    assert!(!unconsumed_queued_source(7, Some((7, Some(8)))));
    assert!(!unconsumed_queued_source(7, Some((8, None))));
    assert!(!unconsumed_queued_source(7, None));

    assert!(turn_evidence_write_allowed(
        TurnEvidenceObservation::Exact,
        7,
        7
    ));
    assert!(turn_evidence_write_allowed(
        TurnEvidenceObservation::Missing,
        8,
        7
    ));
    assert!(!turn_evidence_write_allowed(
        TurnEvidenceObservation::Missing,
        7,
        7
    ));
    assert!(!turn_evidence_write_allowed(
        TurnEvidenceObservation::Mismatch,
        8,
        7
    ));
}

#[test]
fn publication_preparation_fences_append_and_recovery() {
    use cma_core_store::agent_log_reader_rules::{
        preparation_append_matches, preparation_recovery_allowed,
    };

    assert!(preparation_append_matches(7, 7, 4, 4, 0));
    assert!(preparation_append_matches(7, 8, 4, 6, 2));
    assert!(!preparation_append_matches(7, 6, 4, 6, 2));
    assert!(!preparation_append_matches(7, 8, 4, 7, 2));
    assert!(!preparation_append_matches(7, 8, u64::MAX, 0, 1));
    assert!(preparation_append_matches(7, 8, u64::MAX - 1, u64::MAX, 1));

    assert!(preparation_recovery_allowed(true, true, true, false));
    assert!(!preparation_recovery_allowed(false, true, true, false));
    assert!(!preparation_recovery_allowed(true, false, true, false));
    assert!(!preparation_recovery_allowed(true, true, false, false));
    assert!(!preparation_recovery_allowed(true, true, true, true));
}

#[test]
fn publication_preparation_preserves_lineage_and_generations() {
    use cma_core_store::agent_log_reader_rules::{
        preparation_generations_match, preparation_lineage_matches, PublicationLineage,
    };

    let original = PublicationLineage {
        fingerprint: "fingerprint",
        creation_worktree: "worktree",
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
    };
    assert!(preparation_lineage_matches(&original, &original));
    for foreign in [
        PublicationLineage {
            fingerprint: "other",
            ..original
        },
        PublicationLineage {
            creation_worktree: "other",
            ..original
        },
        PublicationLineage {
            owner: "other",
            ..original
        },
        PublicationLineage {
            sandbox: "other",
            ..original
        },
        PublicationLineage {
            workspace: "other",
            ..original
        },
    ] {
        assert!(!preparation_lineage_matches(&original, &foreign));
    }
    assert!(preparation_generations_match((0, 0), (0, 0)));
    assert!(preparation_generations_match((7, 9), (7, 9)));
    assert!(!preparation_generations_match((9, 9), (7, 9)));
    assert!(!preparation_generations_match((7, 0), (7, 9)));
}

#[test]
fn publication_preparation_respects_source_admission_matrix() {
    use cma_core_store::agent_log_reader_rules::{
        classify_preparation_admission as classify, PreparationAdmission as ResultKind,
        PreparationGrant as Grant, RolloverPermission as Permission, SourceFormat,
    };
    use SourceFormat::{Legacy, Segmented};

    for bootstrap in [false, true] {
        assert_eq!(classify(Legacy, Grant::None, bootstrap), ResultKind::Closed);
        assert_eq!(
            classify(Legacy, Grant::Activation, bootstrap),
            ResultKind::Permitted(Permission::Normal)
        );
        assert_eq!(
            classify(Legacy, Grant::Rollover, bootstrap),
            ResultKind::Conflict
        );
        assert_eq!(
            classify(Legacy, Grant::Recovery, bootstrap),
            ResultKind::Permitted(Permission::LegacyRecovery)
        );
    }
    assert_eq!(
        classify(Segmented, Grant::None, false),
        ResultKind::Permitted(Permission::Closed)
    );
    assert_eq!(
        classify(Segmented, Grant::Activation, false),
        ResultKind::Conflict
    );
    assert_eq!(
        classify(Segmented, Grant::Rollover, false),
        ResultKind::Permitted(Permission::Normal)
    );
    assert_eq!(
        classify(Segmented, Grant::Recovery, false),
        ResultKind::Permitted(Permission::SegmentedRecovery)
    );
    for grant in [
        Grant::None,
        Grant::Activation,
        Grant::Rollover,
        Grant::Recovery,
    ] {
        assert_eq!(classify(Segmented, grant, true), ResultKind::Conflict);
    }
}

#[test]
fn publication_plan_rejects_foreign_batches_and_bad_seal_input() {
    use cma_core_store::{
        agent_log_reader_rules::publication_seal_size_fits,
        agent_log_segments::{Head, MIGRATION, READER},
        agent_log_storage::publication_plan::{
            plan_publication, PublicationBatch, PublicationCapacity, RolloverPermission,
            SourceFormat,
        },
    };
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::{spec::BinarySubtype, Binary};

    let head = Head {
        agent_id: "agent".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 50,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 50,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let plan = |binding: (&str, &str, i64), subtype, bytes, key| {
        plan_publication(
            &head,
            Binary {
                subtype,
                bytes: vec![7; bytes],
            },
            PublicationBatch {
                agent_id: binding.0,
                incarnation: binding.1,
                expected_seq: binding.2,
                count: 1,
                encoded_bytes: 75,
            },
            PublicationCapacity {
                limits: (1, 100),
                terminal: false,
            },
            RolloverPermission::Normal,
            SourceFormat::Segmented,
            key,
        )
    };
    let binding = ("agent", head.incarnation.as_str(), 1);
    let max_key = "k".repeat(512);
    let result = plan(binding, BinarySubtype::Generic, 32, &max_key).unwrap();
    let seal = result.seal.unwrap();
    assert_eq!(seal.source_format, "segmented_v1");
    assert_eq!(seal.sealing_operation, max_key);
    assert_eq!(seal.leaf_digests.bytes, vec![7; 32]);
    assert_eq!((seal.ordinal, seal.start_seq, seal.end_seq), (0, 1, 1));
    assert_eq!((seal.entry_count, seal.encoded_bytes), (1, 50));
    assert_eq!(
        (
            result.head.active_ordinal,
            result.head.active_start_seq,
            result.head.last_seq,
            result.head.active_count,
            result.head.lifetime_bytes,
        ),
        (1, 2, 2, 1, 125)
    );
    assert_eq!(result.head.previous_seal, Some(seal.seal_digest));

    for foreign in [
        ("other", binding.1, 1),
        ("agent", "other", 1),
        ("agent", binding.1, 0),
    ] {
        assert!(matches!(
            plan(foreign, BinarySubtype::Generic, 31, ""),
            Err(SandboxStoreError::SequenceConflict)
        ));
    }
    let long_key = "k".repeat(513);
    for (subtype, bytes, key) in [
        (BinarySubtype::Generic, 32, ""),
        (BinarySubtype::Generic, 32, long_key.as_str()),
        (BinarySubtype::Generic, 31, "k"),
        (BinarySubtype::Uuid, 32, "k"),
    ] {
        assert!(matches!(
            plan(binding, subtype, bytes, key),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    assert!(publication_seal_size_fits(1_048_576, 1_048_576));
    assert!(!publication_seal_size_fits(1_048_577, 1_048_576));
}

#[test]
fn encoded_publication_batch_checks_sequences_and_normal_rollover() {
    use cma_core_store::{
        agent_log_reader_rules::{
            classify_normal_rollover, segmented_append_sequence, NormalRolloverDecision,
        },
        agent_log_segments::{Head, MIGRATION, READER},
        agent_log_storage::publication_plan::{normal_rollover_needed, EncodedBatch},
    };
    use layer2_core::{
        sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
        AgentId,
    };

    assert_eq!(segmented_append_sequence(0, 0, 100), Some(1));
    assert_eq!(segmented_append_sequence(7, 1, 9), Some(9));
    assert_eq!(segmented_append_sequence(7, 2, 9), None);
    assert_eq!(segmented_append_sequence(i64::MAX, 0, i64::MAX), None);
    assert_eq!(
        classify_normal_rollover(false, false, false),
        NormalRolloverDecision::Capacity
    );
    assert_eq!(
        classify_normal_rollover(false, true, true),
        NormalRolloverDecision::Keep
    );
    assert_eq!(
        classify_normal_rollover(false, true, false),
        NormalRolloverDecision::Rollover
    );
    assert_eq!(
        classify_normal_rollover(true, true, false),
        NormalRolloverDecision::Keep
    );

    let head = Head {
        agent_id: "agt".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 8,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 10_000,
        active_count: 10_000,
        active_bytes: 10_000,
        previous_seal: None,
        lifetime_count: 10_000,
        lifetime_bytes: 10_000,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 10_000,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let entry = AgentLogEntry {
        agent_id: AgentId("agt".into()),
        seq: 10_001,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "x".into(),
        },
    };
    let document = doc! {"seq": 10_001_i64, "payload": "x"};
    let batch = EncodedBatch::encode(&head, &[entry.clone()], |_| Ok(document.clone())).unwrap();
    let expected = mongodb::bson::serialize_to_vec(&document).unwrap();
    assert_eq!(batch.rows()[0].as_bytes(), expected);
    assert_eq!(batch.binding().expected_seq, 10_000);
    assert_eq!(batch.binding().count, 1);
    assert_eq!(batch.binding().encoded_bytes, expected.len() as i64);
    assert!(normal_rollover_needed(&head, &batch).unwrap());
    let empty = EncodedBatch::encode(&head, &[], |_| unreachable!()).unwrap();
    assert!(!normal_rollover_needed(&head, &empty).unwrap());

    let mut gap = entry.clone();
    gap.seq += 1;
    assert!(matches!(
        EncodedBatch::encode(&head, &[gap], |_| unreachable!()),
        Err(SandboxStoreError::SequenceConflict),
    ));
    let over = vec![entry; 65];
    assert!(matches!(
        EncodedBatch::encode(&head, &over, |_| unreachable!()),
        Err(SandboxStoreError::AgentLogCapacityExceeded),
    ));
}
