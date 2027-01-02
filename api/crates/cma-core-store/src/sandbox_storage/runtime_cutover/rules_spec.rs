verus! {

pub open spec fn cutover_step_rule(initialized: bool, retained: Option<bool>, step: CutoverStep) -> bool {
    match step {
        CutoverStep::Finished => initialized,
        CutoverStep::LookForRetained => !initialized && retained is None,
        CutoverStep::Walk => !initialized && retained == Some(true),
        CutoverStep::Record => !initialized && retained == Some(false),
    }
}

pub open spec fn retained_row_rule<T, E>(quarantined: bool, decoded: &Result<T, E>, row: &RetainedRow<T, E>) -> bool {
    match row {
        RetainedRow::Held => quarantined,
        RetainedRow::Ready(value) => !quarantined && *decoded == Ok(*value),
        RetainedRow::Refused(error) => !quarantined && *decoded == Err(*error),
    }
}

pub open spec fn receipt_reply_rule(write: ReceiptWrite, reply: ReceiptReply) -> bool {
    let confirmed = match write {
        ReceiptWrite::Answered { inserted } => !inserted,
        ReceiptWrite::Failed { retryable, duplicate } => retryable || duplicate,
    };
    match reply {
        ReceiptReply::Recorded => write == (ReceiptWrite::Answered { inserted: true }),
        ReceiptReply::Confirm => confirmed,
        ReceiptReply::Refused => write is Failed && !confirmed,
    }
}

}
