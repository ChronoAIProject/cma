verus! {
    pub open spec fn failed_admission_history_rule(sandbox: &str, query: FailedAdmissionHistory<'_>) -> bool {
        &&& query.sandbox@ == sandbox@
        &&& query.sandbox_field@ == "sandbox_id"@
        &&& query.kind_field@ == "record.kind.type"@
        &&& query.membership@ == "$in"@
        &&& query.sequence_field@ == "seq"@
        &&& query.boundaries@[0]@ == "status_changed"@
        &&& query.boundaries@[1]@ == "runtime_recovery_admitted"@
        &&& query.boundaries@[2]@ == "revived"@
        &&& query.boundaries@[3]@ == "rotated"@
        &&& query.sequence_order == -1
        &&& query.limit == 3
    }

    pub open spec fn applied_admission_receipt_rule(
        sandbox: &str, status: SandboxStatus, at: &str, query: Option<AppliedAdmissionReceipt<'_>>,
    ) -> bool {
        &&& (query is Some) == (status is Pausing || status is Reviving || status is Retiring)
        &&& query matches Some(lookup) ==> {
            &&& lookup.sandbox@ == sandbox@
            &&& lookup.sandbox_field@ == "sandbox_id"@
            &&& lookup.command_field@ == "record.envelope.command"@
            &&& lookup.time_field@ == "record.status.at"@
            &&& lookup.queued_field@ == "queued"@
            &&& lookup.status_field@ == "record.status.status"@
            &&& lookup.disposition_field@ == "record.status.disposition"@
            &&& lookup.at@ == at@
            &&& !lookup.queued
            &&& lookup.status@ == "applied"@
            &&& lookup.disposition@ == "scheduled"@
            &&& lookup.limit == 2
            &&& (lookup.command@ == "pause"@) == (status is Pausing)
            &&& (lookup.command@ == "revive"@) == (status is Reviving)
            &&& (lookup.command@ == "retire"@) == (status is Retiring)
        }
    }

    pub open spec fn executing_receipt_lookup_rule(
        ids: Seq<&str>, max_page: u16, query: Option<ExecutingReceiptLookup<'_>>,
    ) -> bool {
        &&& (query is None) == (ids.len() == 0)
        &&& query matches Some(lookup) ==> {
            &&& lookup.ids@ == ids
            &&& lookup.field@ == "_id"@
            &&& lookup.set_operator@ == "$in"@
            &&& lookup.batch_size as int == max_page as int + 1
        }
    }

    #[verifier::prophetic]
    pub open spec fn failed_admission_snapshot_rule<
        T, S, E, D: FnOnce(T) -> Result<S, E>, C: FnOnce(&S, &S) -> bool,
    >(row: Option<T>, requested: &S, decode: D, same: C, result: Result<bool, E>) -> bool {
        match row {
            None => result == Ok(false),
            Some(row) => exists |read: Result<S, E>| #[trigger] decode.ensures((row,), read)
                && match read {
                    Err(failure) => result == Err(failure),
                    Ok(current) => result matches Ok(matches_requested)
                        && same.ensures((&current, requested), matches_requested),
                },
        }
    }

    /// The decoder has one result for this row, with one exact error when it refuses.
    #[verifier::prophetic]
    pub open spec fn one_snapshot_reading<T, S, E, D: FnOnce(T) -> Result<S, E>>(decode: D, row: T) -> bool {
        forall |one: Result<S, E>, other: Result<S, E>|
            #[trigger] decode.ensures((row,), one) && #[trigger] decode.ensures((row,), other) ==> one == other
    }

    /// The comparison has one answer for this pair.
    #[verifier::prophetic]
    pub open spec fn one_snapshot_answer<S, C: FnOnce(&S, &S) -> bool>(same: C, decoded: S, requested: &S) -> bool {
        !(same.ensures((&decoded, requested), true) && same.ensures((&decoded, requested), false))
    }
}
