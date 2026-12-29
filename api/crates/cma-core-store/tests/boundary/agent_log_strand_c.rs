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
