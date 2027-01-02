use cma_sandbox_contract::home_snapshot_job::HomeSnapshotExportJobPhase;
use vstd::prelude::*;

verus! {

pub fn check_job_ready() {
    use HomeSnapshotExportJobPhase::*;
    let ready = Ready.is_ready();
    let pending = Pending.is_ready();
    let exporting = Exporting.is_ready();
    let failed = Failed.is_ready();
    assert(ready && !pending && !exporting && !failed); // checks home_snapshot_job_ready with home_snapshot_job_client::check_job_ready in boundary::home_snapshot_job::only_a_ready_job_allows_the_export
}

}
