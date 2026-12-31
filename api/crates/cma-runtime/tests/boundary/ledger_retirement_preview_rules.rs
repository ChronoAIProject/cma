use cma_runtime::ledger_retirement_preview_rules::{retirement_snapshot_lineage, SnapshotLineage};

#[test]
fn retirement_preview_binds_all_three_lineage_fields() {
    let snapshot = SnapshotLineage {
        sandbox: b"sandbox-a",
        home: b"home-a",
        generation: 7,
    };
    assert!(retirement_snapshot_lineage(
        snapshot,
        b"sandbox-a",
        Some(b"home-a"),
        7
    ));
    assert!(!retirement_snapshot_lineage(
        snapshot,
        b"sandbox-b",
        Some(b"home-a"),
        7
    ));
    assert!(!retirement_snapshot_lineage(
        snapshot,
        b"sandbox-a",
        Some(b"home-b"),
        7
    ));
    assert!(!retirement_snapshot_lineage(
        snapshot,
        b"sandbox-a",
        Some(b"home-a"),
        8
    ));
    assert!(!retirement_snapshot_lineage(
        snapshot,
        b"sandbox-a",
        None,
        7
    ));
}
