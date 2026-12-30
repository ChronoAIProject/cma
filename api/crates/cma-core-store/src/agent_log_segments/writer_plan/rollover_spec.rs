verus! {
    use super::capacity::{publication_ceiling, publication_segment_fits};

    pub open spec fn append_batch_size_valid(pending: usize, allowed: bool) -> bool {
        allowed == (pending <= 64)
    }

    pub open spec fn normal_rollover_rule(
        active: (i64, i64),
        pending: (i64, i64),
        result: Option<bool>,
    ) -> bool {
        let fits_empty = publication_segment_fits(AppendCapacity::Normal, (0, 0), pending, true);
        match result {
            None => !fits_empty,
            Some(required) => fits_empty &&
                (required == (pending.0 != 0 &&
                    publication_segment_fits(AppendCapacity::Normal, active, pending, false))),
        }
    }

    pub open spec fn rollover_action_rule(
        source: SourceFormat,
        permission: RolloverPermission,
        ordinal: i64,
        class: AppendCapacity,
        active: (i64, i64),
        pending: (i64, i64),
        result: Result<RolloverAction, RolloverRefusal>,
    ) -> bool {
        let legacy = source is Legacy;
        let closed = permission is Closed;
        let recovery = permission is LegacyRecovery || permission is SegmentedRecovery;
        let compatible_source = (legacy ==> ordinal == 0)
            && (permission is LegacyRecovery ==> legacy)
            && (permission is SegmentedRecovery ==> !legacy);
        let valid_recovery = recovery ==> (pending.0 == 0 && class is Normal);
        let fits_empty = publication_segment_fits(class, (0, 0), pending, true);
        let (normal_count, normal_bytes) = publication_ceiling(AppendCapacity::Normal);
        let must_seal = recovery
            || (legacy && (active.0 as int >= normal_count || active.1 as int >= normal_bytes))
            || (pending.0 != 0 && publication_segment_fits(class, active, pending, false));
        let can_seal = active.0 != 0 && (legacy || class is Normal);
        let passes_initial_checks = compatible_source && !(legacy && closed);
        let admitted = passes_initial_checks && fits_empty && valid_recovery;
        match result {
            Err(RolloverRefusal::Corrupt) =>
                !compatible_source || (passes_initial_checks && fits_empty && !valid_recovery),
            Err(RolloverRefusal::Capacity) =>
                (passes_initial_checks && !fits_empty) || (admitted && must_seal && !can_seal),
            Err(RolloverRefusal::AdmissionClosed) =>
                (compatible_source && legacy && closed) ||
                    (admitted && must_seal && can_seal && closed),
            Ok(RolloverAction::Append) => admitted && !must_seal,
            Ok(RolloverAction::Seal) => admitted && must_seal && can_seal && !closed,
        }
    }
}
