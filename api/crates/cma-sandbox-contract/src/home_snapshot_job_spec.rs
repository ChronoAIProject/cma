verus! {

pub open spec fn home_snapshot_job_ready(phase: HomeSnapshotExportJobPhase, ready: bool) -> bool {
    ready <==> phase is Ready
}

}
