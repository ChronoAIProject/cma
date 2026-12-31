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

    pub open spec fn first_refused_rule(writes: &[(usize, i32)], first: Option<(usize, i32)>) -> bool {
        match first {
            None => writes@.len() == 0,
            Some(first) => {
                &&& writes@.contains(first)
                &&& forall|i: int| 0 <= i < writes@.len() ==> first.0 <= (#[trigger] writes@[i]).0
            },
        }
    }

    pub open spec fn text_at(message: Seq<u8>, at: int, text: Seq<u8>) -> bool {
        &&& 0 <= at && at + text.len() <= message.len()
        &&& forall|i: int| 0 <= i < text.len() ==> (#[trigger] text[i]) == message[at + i]
    }

    pub open spec fn first_text(message: Seq<u8>, from: int, text: Seq<u8>, at: int) -> bool {
        &&& from <= at && text_at(message, at, text)
        &&& forall|i: int| from <= i < at ==> !#[trigger] text_at(message, i, text)
    }

    pub open spec fn text_place_rule(message: &[u8], from: usize, text: &[u8], place: Option<usize>) -> bool {
        match place {
            Some(at) => first_text(message@, from as int, text@, at as int),
            None => forall|i: int| from <= i ==> !#[trigger] text_at(message@, i, text@),
        }
    }

    pub open spec fn index_name(message: Seq<u8>, collection: int, start: int, end: int) -> bool {
        &&& first_text(message, 0, b" collection: "@, collection)
        &&& first_text(message, collection + 13, b" dup key:"@, end)
        &&& collection + 13 < start <= end && message[start - 1] == 46u8
        &&& forall|i: int| start <= i < end ==> (#[trigger] message[i]) != 46u8
    }

    pub open spec fn names_index(message: Seq<u8>, start: int, end: int) -> bool {
        exists|collection: int| index_name(message, collection, start, end)
    }

    pub open spec fn index_name_range_rule(message: &[u8], range: Option<(usize, usize)>) -> bool {
        match range {
            Some((start, end)) => names_index(message@, start as int, end as int),
            None => forall|start: int, end: int| !names_index(message@, start, end),
        }
    }
}
