use cma_core_store::workspace_revival::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_stored_epoch_is_kept(stored: i64)
        requires stored > 0,
    {
        let kept = revival_epoch(Some(stored));
        let first = revival_epoch(None);
        assert(kept as int == stored as int && first == 0); // checks revival_epoch_rule as workspace-revival-epoch with workspace_revival_client::a_stored_epoch_is_kept in workspace_revival::revival_rules_keep_the_epoch_and_advance_one_event
    }

    pub fn the_event_follows_the_stored_one() {
        let next = revival_sequence(Some(7));
        let last = revival_sequence(Some(i64::MAX));
        let absent = revival_sequence(None);
        assert(next == Some(8i64) && last is None && absent is None); // checks revival_sequence_rule as workspace-revival-sequence with workspace_revival_client::the_event_follows_the_stored_one in workspace_revival::revival_rules_keep_the_epoch_and_advance_one_event
    }
}
