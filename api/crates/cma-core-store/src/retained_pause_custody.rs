//! Decisions on persisted Pause receipts used by a later Revive.

use cma_operation_runner::workspace::displacement::{workspace_pause_stop, WorkspaceRuntimePin};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

pub mod observation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_pause_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseEvidence<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub terminal_digest: &'a str,
    pub receipt_digest: &'a str,
    pub generation: u64,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseBinding<'a> {
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PauseReceipt<'a> {
    Unread,
    Observed(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseCustody {
    Refused,
    ReadReceipt,
    Accepted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseDigestShape {
    WrongWidth,
    NotHex,
    Exact,
}

/// Rule — Require 64 bytes before checking the hexadecimal alphabet, with both letter cases accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(shape => ensures pause_digest_result(bytes@, shape)))]
#[allow(
    clippy::needless_range_loop,
    reason = "The index witnesses the exact checked prefix"
)]
pub fn pause_digest(bytes: &[u8]) -> PauseDigestShape {
    if bytes.len() != 64 {
        return PauseDigestShape::WrongWidth;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        bytes.len() == 64,
        forall |i: int| 0 <= i < index ==> pause_hex_byte(#[trigger] bytes@[i]),
    ))]
    for index in 0..bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_hexdigit() {
            return PauseDigestShape::NotHex;
        }
    }
    PauseDigestShape::Exact
}

/// Rule — Read the receipt only for the matching generation and boot, with valid terminal evidence for a recorded Stop. Accept only the exact receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_binding_custody_result(pause, binding, recorded_stop, receipt, result)))]
pub fn pause_binding_custody(
    pause: PauseEvidence<'_>,
    binding: Option<PauseBinding<'_>>,
    recorded_stop: bool,
    receipt: PauseReceipt<'_>,
) -> PauseCustody {
    let Some(binding) = binding else {
        return PauseCustody::Refused;
    };
    if recorded_stop
        && (pause.operation.is_empty()
            || pause.fence == 0
            || !matches!(
                pause_digest(pause.terminal_digest.as_bytes()),
                PauseDigestShape::Exact
            ))
    {
        return PauseCustody::Refused;
    }
    if binding.generation != Some(pause.generation)
        || !matches!(binding.boot, Some(boot) if boot == pause.boot)
    {
        return PauseCustody::Refused;
    }
    match receipt {
        PauseReceipt::Unread => PauseCustody::ReadReceipt,
        PauseReceipt::Observed(Some(actual)) if actual == pause.receipt_digest => {
            PauseCustody::Accepted
        }
        PauseReceipt::Observed(_) => PauseCustody::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoricalPause<'a> {
    pub previous: (MajorOpKind, OpExecPhase, &'a str, u64),
    pub original: PauseBinding<'a>,
    pub pinned: WorkspaceRuntimePin<'a>,
    pub paused: WorkspaceRuntimePin<'a>,
    pub successor_home: &'a str,
}

/// Rule — A retained Pause must precede a distinct Revive at a higher fence. A historical Workspace Stop also needs the exact previous lease, original receipt, pinned Runtime and successor Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_pause_custody_result(pause, revive, history, receipt, result)))]
pub fn historical_pause_custody(
    pause: PauseEvidence<'_>,
    revive: (&str, u64),
    history: Option<HistoricalPause<'_>>,
    receipt: PauseReceipt<'_>,
) -> PauseCustody {
    if let Some(history) = history {
        let (kind, phase, operation, fence) = history.previous;
        if !matches!(kind, MajorOpKind::PauseSandbox)
            || !matches!(phase, OpExecPhase::Executing)
            || operation.is_empty()
            || operation != pause.operation
            || fence != pause.fence
        {
            return PauseCustody::Refused;
        }
        match pause_binding_custody(pause, Some(history.original), false, receipt) {
            PauseCustody::Accepted => {}
            result => return result,
        }
    }
    if pause.operation.is_empty()
        || revive.0.is_empty()
        || pause.operation == revive.0
        || pause.fence == 0
        || pause.fence >= revive.1
        || !matches!(
            pause_digest(pause.terminal_digest.as_bytes()),
            PauseDigestShape::Exact
        )
        || !matches!(
            pause_digest(pause.receipt_digest.as_bytes()),
            PauseDigestShape::Exact
        )
    {
        return PauseCustody::Refused;
    }
    if let Some(history) = history {
        if history.successor_home != history.pinned.home_identity
            || !workspace_pause_stop(history.pinned, history.paused)
        {
            return PauseCustody::Refused;
        }
    }
    PauseCustody::Accepted
}
