verus! {

pub open spec fn durable_outcome_rule<'a>(sequence: u64, stored: Option<StoredOutcome<'a>>, reply: WriteReply, result: Outcome<'a>) -> bool {
    let record = stored->Some_0;
    let original = stored is Some && record.sequence == sequence;
    let written = record.delivery is WriteConfirmed || record.delivery is ExecutionObserved;
    let uncertain = record.delivery is RecoveryRequired;
    let unwritten = record.delivery is PreWriteFailed;
    match result {
        Outcome::Replaced => !original,
        Outcome::AlreadyWritten => original && written,
        Outcome::Recovering(detail) => original && uncertain && !(reply is Confirmed) && detail == record.detail,
        Outcome::Unwritten(detail) => original && unwritten && detail == record.detail,
        Outcome::ApplyReply => original && !written && !unwritten && (!uncertain || reply is Confirmed),
    }
}

}
