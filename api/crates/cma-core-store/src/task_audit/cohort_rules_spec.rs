verus! {
    pub open spec fn audit_cohort_page_rule(lower: &str, upper: &str, plan: CohortPage) -> bool {
        &&& plan.index@ == "agent_command_admission_cohort"@
        &&& plan.lower@ == lower@ && plan.upper@ == upper@
        &&& plan.admitted_field@ == "record.receipt.admitted_at"@
        &&& plan.command_field@ == "record.receipt.envelope.command.type"@
        &&& plan.command_type@ == "message"@
        &&& plan.lower_op@ == "$gte"@ && plan.upper_op@ == "$lt"@
        &&& plan.tie_breaker@ == "_id"@ && plan.sort_order == 1
        &&& plan.limit == 10_001 && plan.batch_size == 50 && plan.max_ms == 1_000
    }

    pub open spec fn audit_cohort_count_rule(count: u64, allowed: bool) -> bool {
        allowed <==> count <= 10_000
    }

    pub open spec fn audit_cohort_charge_rule(
        current: CohortBudget, row_bytes: usize, result: Option<CohortBudget>,
    ) -> bool {
        let rows = current.rows as int + 1;
        let bytes = current.bytes as int + row_bytes as int;
        match result {
            Some(next) => next.rows as int == rows && next.bytes as int == bytes
                && rows <= 10_000 && bytes <= 16_777_216,
            None => rows > 10_000 || bytes > 16_777_216,
        }
    }

    pub open spec fn audit_cohort_exhausted_rule(expected: u64, observed: u64, exact: bool) -> bool {
        exact <==> expected == observed
    }

    pub open spec fn audit_cohort_timestamp_rule(
        lower: u64, upper: u64, admitted: Option<u64>, valid: bool,
    ) -> bool {
        valid <==> admitted.is_some() && lower <= admitted.unwrap() && admitted.unwrap() < upper
    }

    pub open spec fn audit_cohort_row_id_rule(observed: Option<&str>, id: Option<&str>) -> bool {
        match id {
            Some(value) => observed.is_some() && value@ == observed.unwrap()@ && value@.len() > 0,
            None => observed.is_none() || observed.unwrap()@.len() == 0,
        }
    }

    pub open spec fn audit_cohort_row_unique_rule(inserted: bool, outcome: Result<(), &str>) -> bool {
        match outcome {
            Ok(()) => inserted,
            Err(label) => !inserted && label@ == "invalid_snapshot"@,
        }
    }

    pub open spec fn audit_cohort_command_rule(inserted: bool, dispatched: bool, action: CohortCommand) -> bool {
        match action {
            CohortCommand::Report(label) => !inserted && label@ == "duplicate_admission"@,
            CohortCommand::Undispatched => inserted && !dispatched,
            CohortCommand::Observe => inserted && dispatched,
        }
    }

    pub open spec fn audit_snapshot_recheck_rule<T>(
        report: T, expected: CollectionIdentity, observed: CollectionIdentity, result: Result<T, &str>,
    ) -> bool {
        let same_collection = expected.subtype == observed.subtype && expected.bytes@ =~= observed.bytes@;
        match result {
            Ok(output) => same_collection && output == report,
            Err(label) => !same_collection && label@ == "invalid_snapshot"@,
        }
    }

    pub open spec fn audit_snapshot_abort_rule<T, E>(
        sample: Result<T, &str>, aborted: Result<(), E>, result: Result<T, &str>,
    ) -> bool {
        &&& aborted.is_ok() ==> result == sample
        &&& aborted.is_err() ==> (result matches Err(label) && label@ == "database"@)
    }

    pub open spec fn audit_cohort_row_rule<C, E>(decoded: Result<C, E>, row: CohortRow<C>) -> bool {
        match row {
            CohortRow::Invalid => decoded.is_err(),
            CohortRow::Process(command) => decoded.is_ok() && decoded->Ok_0 == command,
        }
    }
}
