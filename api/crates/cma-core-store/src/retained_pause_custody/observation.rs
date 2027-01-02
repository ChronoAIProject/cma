//! Qualification of the original Pause receipt serialization result.

use super::{
    historical_pause_custody, pause_binding_custody, HistoricalPause, PauseBinding, PauseCustody,
    PauseEvidence, PauseReceipt,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PauseReceiptSubject<'a> {
    Binding(Option<PauseBinding<'a>>, bool),
    Historical((&'a str, u64), HistoricalPause<'a>),
}

// Rule — Read the receipt only for a qualified Pause, then use the original digest result to complete custody.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures pause_receipt_custody_result(pause, subject, digest, answer)))]
pub fn pause_receipt_custody<E>(
    pause: PauseEvidence<'_>,
    subject: PauseReceiptSubject<'_>,
    digest: Option<Result<&str, E>>,
) -> PauseCustody {
    let receipt = match digest {
        None => PauseReceipt::Unread,
        Some(Ok(digest)) => PauseReceipt::Observed(Some(digest)),
        Some(Err(_)) => PauseReceipt::Observed(None),
    };
    match subject {
        PauseReceiptSubject::Binding(binding, recorded_stop) => {
            pause_binding_custody(pause, binding, recorded_stop, receipt)
        }
        PauseReceiptSubject::Historical(revive, history) => {
            historical_pause_custody(pause, revive, Some(history), receipt)
        }
    }
}
