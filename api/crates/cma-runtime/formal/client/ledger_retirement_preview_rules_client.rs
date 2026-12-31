use cma_runtime::ledger_retirement_preview_rules::{retirement_snapshot_lineage, SnapshotLineage};
use vstd::prelude::*;

verus! {
    pub fn check_retirement_snapshot_lineage(
        snapshot: SnapshotLineage<'_>,
        sandbox: &[u8],
        home: Option<&[u8]>,
        generation: u64,
    ) {
        let allowed = retirement_snapshot_lineage(snapshot, sandbox, home, generation);
        assert(generation != snapshot.generation ==> !allowed); // checks retirement_snapshot_lineage_rule as ledger-retirement-preview-lineage with ledger_retirement_preview_rules_client::check_retirement_snapshot_lineage in ledger_retirement_preview_rules::retirement_preview_binds_all_three_lineage_fields
        assert(home is None ==> !allowed);
        let home: &[u8] = &[b'h'];
        let sandbox: &[u8] = &[b's'];
        let ready = retirement_snapshot_lineage(
            SnapshotLineage { sandbox, home, generation: 7 },
            sandbox,
            Some(home),
            7,
        );
        assert(ready);
    }
}
