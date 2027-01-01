verus! {
    pub open spec fn writer_preflight_rule(
        head: PublicationBinding<'_>,
        batch: PublicationBinding<'_>,
        key_bytes: usize,
        generic: bool,
        leaf_bytes: usize,
        active_count: i64,
        result: Result<(), PreflightRefusal>,
    ) -> bool {
        let custody = head.agent@ == batch.agent@
            && head.incarnation@ == batch.incarnation@
            && head.last_seq == batch.last_seq;
        let expected = active_count as int * 32;
        let expected_fits = i64::MIN as int <= expected <= i64::MAX as int;
        let stored_fits = leaf_bytes as int <= i64::MAX as int;
        let width_matches = if expected_fits && stored_fits {
            leaf_bytes as int == expected
        } else {
            !expected_fits && !stored_fits
        };
        let envelope = 1 <= key_bytes <= 512 && generic && width_matches;
        match result {
            Err(PreflightRefusal::SequenceConflict) => !custody,
            Err(PreflightRefusal::Corrupt) => custody && !envelope,
            Ok(()) => custody && envelope,
        }
    }
}
