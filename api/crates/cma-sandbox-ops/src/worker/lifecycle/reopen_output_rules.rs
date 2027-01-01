//! Output receipt and failure decisions used by the retained reopen recorder.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reopen_output_rules_spec.rs");

// Rule — A delivered receipt keeps its identity. A lost effect without a receipt refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_output_receipt_rule(receipt, lost, result)))]
pub fn reopen_output_receipt<Receipt>(
    receipt: Option<Receipt>,
    lost: bool,
) -> Result<Option<Receipt>, ()> {
    match receipt {
        Some(receipt) => Ok(Some(receipt)),
        None if lost => Err(()),
        None => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenRecordingFailure {
    NotFound,
    StaleGeneration,
    InvalidState,
    Corrupt,
    ReopenOutputDiscontinuity,
    CapacityExceeded,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenRecordingAction {
    Retry,
    TerminalDiscontinuity,
    Refuse,
}

// Rule — Retry an unavailable recorder. Reject a discontinuity as terminal only when requested.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_recording_failure_rule(failure, terminal_discontinuity, result)))]
pub fn reopen_recording_failure(
    failure: ReopenRecordingFailure,
    terminal_discontinuity: bool,
) -> ReopenRecordingAction {
    match failure {
        ReopenRecordingFailure::Unavailable => ReopenRecordingAction::Retry,
        ReopenRecordingFailure::ReopenOutputDiscontinuity if terminal_discontinuity => {
            ReopenRecordingAction::TerminalDiscontinuity
        }
        _ => ReopenRecordingAction::Refuse,
    }
}

// Rule — An observed opener refusal takes precedence over output failure. Opener success does not.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_output_failure_rule(opening, output_error, result)))]
pub fn reopen_output_failure<T, E>(opening: Option<Result<T, E>>, output_error: E) -> E {
    match opening {
        Some(Err(error)) => error,
        Some(Ok(_)) | None => output_error,
    }
}
