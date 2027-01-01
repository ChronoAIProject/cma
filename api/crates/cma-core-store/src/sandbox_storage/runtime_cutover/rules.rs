//! When the native cutover is finished, which rows it skips, and when its receipt counts as written.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CutoverStep {
    Finished,
    LookForRetained,
    Walk,
    Record,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetainedRow<T> {
    Held,
    Ready(T),
    Damaged,
}

/// The driver's answer to the receipt upsert.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptWrite {
    Answered { inserted: bool },
    Failed { retryable: bool, duplicate: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptReply {
    Recorded,
    Confirm,
    Refused,
}

/// Rule — A recorded receipt ends the cutover. Without one, the rows are walked only when a retained Sandbox was found.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures cutover_step_rule(initialized, retained, step)))]
pub fn cutover_step(initialized: bool, retained: Option<bool>) -> CutoverStep {
    if initialized {
        return CutoverStep::Finished;
    }
    match retained {
        None => CutoverStep::LookForRetained,
        Some(true) => CutoverStep::Walk,
        Some(false) => CutoverStep::Record,
    }
}

/// Rule — A row in quarantine stays held. Any other row is used when it can be read, and is damaged when it cannot.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures retained_row_rule(quarantined, decoded, row)))]
pub fn retained_row<T>(quarantined: bool, decoded: Option<T>) -> RetainedRow<T> {
    match decoded {
        _ if quarantined => RetainedRow::Held,
        Some(value) => RetainedRow::Ready(value),
        None => RetainedRow::Damaged,
    }
}

/// Rule — Only an inserted receipt is recorded at once. An existing one, a passing failure and a duplicate key are confirmed by reading. Any other failure is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures receipt_reply_rule(write, reply)))]
pub fn receipt_reply(write: ReceiptWrite) -> ReceiptReply {
    match write {
        ReceiptWrite::Answered { inserted: true } => ReceiptReply::Recorded,
        ReceiptWrite::Answered { inserted: false } => ReceiptReply::Confirm,
        ReceiptWrite::Failed {
            retryable,
            duplicate,
        } if retryable || duplicate => ReceiptReply::Confirm,
        ReceiptWrite::Failed { .. } => ReceiptReply::Refused,
    }
}
