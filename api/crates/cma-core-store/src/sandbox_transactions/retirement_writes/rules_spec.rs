verus! {
    pub open spec fn write_matched(check: WriteCheck, matched: u64, upserted: bool) -> bool {
        match check {
            WriteCheck::None => true,
            WriteCheck::MatchedOne | WriteCheck::MatchedOneCommand => matched == 1,
            WriteCheck::MatchedOneOrUpserted => matched == 1 || upserted,
        }
    }

    pub open spec fn retirement_write_result_rule(
        check: WriteCheck, matched: u64, upserted: bool, result: RetirementWriteResult,
    ) -> bool {
        &&& (result is Applied) <==> write_matched(check, matched, upserted)
        &&& result is Conflict ==> check is MatchedOne
        &&& result is CommandConflict ==> check is MatchedOneCommand
        &&& result is ProofMissing ==> check is MatchedOneOrUpserted
    }

    pub open spec fn bulk_write_unsupported_rule(failure: BulkFailure, unsupported: bool) -> bool {
        match failure {
            BulkFailure::IncompatibleServer => unsupported,
            BulkFailure::Command(code) => unsupported == (code == 59),
            BulkFailure::Other => !unsupported,
        }
    }

    pub open spec fn duplicate_refused(refused: RefusedWrite) -> bool {
        match refused {
            RefusedWrite::InBatch { concern, first_code } => !concern && first_code == Some(11_000i32),
            RefusedWrite::Single { duplicate_key } => duplicate_key,
        }
    }

    pub open spec fn has_own_meaning(class: Option<WriteErrorClass>) -> bool {
        class is Some && !(class->0 is Default)
    }

    pub open spec fn retirement_write_failure_rule(
        unknown_commit: bool, refused: RefusedWrite, class: Option<WriteErrorClass>, step: WriteFailureStep,
    ) -> bool {
        &&& !(step is Driver) ==> !unknown_commit && duplicate_refused(refused) && has_own_meaning(class)
        &&& step is Driver ==> unknown_commit || !duplicate_refused(refused) || !has_own_meaning(class)
        &&& step is OutboxDebt ==> class->0 is OutboxDebt
        &&& step is SequenceConflict ==> class->0 is SandboxEvent
        &&& step is Conflict ==> class->0 is SegmentedLog
        &&& step is OperationClaim ==> class->0 is OperationClaim
    }

    pub open spec fn names_outbox_identity(write: FailedIndex<'_>) -> bool {
        &&& write.code == 11_000
        &&& write.index is Some
        &&& (write.index->0)@ == "outbox_debts index: _id_"@ || (write.index->0)@ == "outbox_debts index: debt_key_1"@
    }

    pub open spec fn all_name_outbox_identity(writes: &[FailedIndex<'_>]) -> bool {
        writes@.len() > 0 && forall|i: int| 0 <= i < writes@.len() ==> names_outbox_identity(writes@[i])
    }

    pub open spec fn outbox_identity_duplicate_rule(
        unknown_commit: bool, concern: bool, writes: &[FailedIndex<'_>], duplicate: bool,
    ) -> bool {
        &&& duplicate ==> !unknown_commit && !concern && all_name_outbox_identity(writes)
        &&& !unknown_commit && !concern && all_name_outbox_identity(writes) ==> duplicate
    }
}
