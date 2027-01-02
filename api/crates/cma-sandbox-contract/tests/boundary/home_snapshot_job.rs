use cma_sandbox_contract::home_snapshot_job::HomeSnapshotExportJobPhase;

#[test]
fn only_a_ready_job_allows_the_export() {
    use HomeSnapshotExportJobPhase::*;
    assert!(Ready.is_ready());
    for unready in [Pending, Exporting, Failed] {
        assert!(!unready.is_ready());
    }
}
