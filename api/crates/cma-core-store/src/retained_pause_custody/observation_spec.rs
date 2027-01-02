use super::{historical_pause_custody_result, pause_binding_custody_result};

verus! {

pub open spec fn pause_receipt_custody_result<E>(
    pause: PauseEvidence<'_>, subject: PauseReceiptSubject<'_>, digest: Option<Result<&str, E>>,
    answer: PauseCustody,
) -> bool {
    let receipt = match digest {
        None => PauseReceipt::Unread,
        Some(Ok(digest)) => PauseReceipt::Observed(Some(digest)),
        Some(Err(_)) => PauseReceipt::Observed(None),
    };
    match subject {
        PauseReceiptSubject::Binding(binding, recorded_stop) =>
            pause_binding_custody_result(pause, binding, recorded_stop, receipt, answer),
        PauseReceiptSubject::Historical(revive, history) =>
            historical_pause_custody_result(pause, revive, Some(history), receipt, answer),
    }
}

}
