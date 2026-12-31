verus! {
    pub open spec fn writer_head_signed(value: int) -> bool {
        i64::MIN as int <= value <= i64::MAX as int
    }

    pub open spec fn writer_head_successor(
        current: HeadCoordinates,
        source: SourceFormat,
        action: &RolloverAction,
        batch: (i64, i64),
        result: Result<HeadCoordinates, HeadRefusal>,
    ) -> bool {
        let sealing = *action is Seal;
        let ordinal_step: int = if sealing { 1 } else { 0 };
        let ordinal = current.active_ordinal as int + ordinal_step;
        let first: int = if sealing { current.last_seq as int + 1 } else { current.active_start_seq as int };
        let revision: int = if source is Legacy { 1 } else { current.revision as int + 1 };
        let last = current.last_seq as int + batch.0 as int;
        let prior_count: int = if sealing { 0 } else { current.active_count as int };
        let prior_bytes: int = if sealing { 0 } else { current.active_bytes as int };
        let count = batch.0 as int + prior_count;
        let bytes = batch.1 as int + prior_bytes;
        let lifetime = current.lifetime_bytes as int + batch.1 as int;
        let start_fits = writer_head_signed(ordinal) && writer_head_signed(first) && writer_head_signed(revision);
        let seq_fits = i64::MIN as int <= last <= 9_007_199_254_740_991;
        let totals_fit = writer_head_signed(count) && writer_head_signed(bytes) && writer_head_signed(lifetime);
        match result {
            Err(HeadRefusal::Corrupt) => !start_fits || (seq_fits && !totals_fit),
            Err(HeadRefusal::SequenceConflict) => start_fits && !seq_fits,
            Ok(next) => {
                &&& start_fits && seq_fits && totals_fit
                &&& next.active_ordinal as int == ordinal
                &&& next.active_start_seq as int == first
                &&& next.revision as int == revision
                &&& next.last_seq as int == last
                &&& next.active_count as int == count
                &&& next.active_bytes as int == bytes
                &&& next.lifetime_bytes as int == lifetime
            }
        }
    }
}
