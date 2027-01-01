use cma_core_store::snapshot_sandbox_read::rules::snapshot_uses_batch;
use vstd::prelude::*;

verus! {
    pub fn standalone_batch_flag_cannot_change_the_individual_read() {
        let both = snapshot_uses_batch(true, true);
        let lacks_snapshot = snapshot_uses_batch(false, true);
        let lacks_batch = snapshot_uses_batch(true, false);
        assert(both && !lacks_snapshot && !lacks_batch); // checks snapshot_batch_rule as snapshot-sandbox-read-batch with snapshot_sandbox_read_client::standalone_batch_flag_cannot_change_the_individual_read in snapshot_sandbox_read::batch_requires_the_existing_snapshot_and_batch_switches
    }
}
