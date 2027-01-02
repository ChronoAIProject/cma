//! Order the terminal readback of the exact retained Home and its original dispatch.

use cma_sandbox_domain::lease::MajorOpKind;
use layer3_adapter::{same_prepared_volume_receipt, HomeVolumeRequest, PreparedVolumeReceipt};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_home_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalDetachedHome<D, H> {
    Stored {
        row: Option<D>,
        expected: Option<H>,
    },
    Decoded {
        matches_expected: bool,
        has_dispatch: bool,
    },
    FailedHome {
        released: bool,
        has_native_pool: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalDetachedStep<D, H> {
    Ordinary,
    Conflict,
    Decode { row: D, expected: H },
    CheckFailedHome,
    CheckReceipt,
}

/// Detached rollback requires its exact row and an unreleased detached Home.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures terminal_detached_home_result(observed, step),
))]
pub fn terminal_detached_home<D, H>(
    observed: TerminalDetachedHome<D, H>,
) -> TerminalDetachedStep<D, H> {
    match observed {
        TerminalDetachedHome::Stored {
            row: Some(row),
            expected: Some(expected),
        } => TerminalDetachedStep::Decode { row, expected },
        TerminalDetachedHome::Stored {
            row: None,
            expected: None,
        } => TerminalDetachedStep::Ordinary,
        TerminalDetachedHome::Decoded {
            matches_expected: true,
            has_dispatch: false,
        } => TerminalDetachedStep::CheckFailedHome,
        TerminalDetachedHome::FailedHome {
            released: false,
            has_native_pool: false,
        } => TerminalDetachedStep::CheckReceipt,
        _ => TerminalDetachedStep::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalHomeAck<'a> {
    Accepted {
        retained: Option<&'a PreparedVolumeReceipt<'a>>,
        observed: &'a PreparedVolumeReceipt<'a>,
    },
    Observe,
    Other {
        has_retained_receipt: bool,
    },
}

/// An Accepted acknowledgement must match the failed parent's retained receipt.
/// An outstanding original can still settle with dispatch debt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures terminal_home_ack_result(acknowledgement, valid),
))]
pub fn terminal_home_ack_matches(acknowledgement: TerminalHomeAck<'_>) -> bool {
    match acknowledgement {
        TerminalHomeAck::Accepted { retained, observed } => match retained {
            Some(receipt) => same_prepared_volume_receipt(receipt, observed),
            None => false,
        },
        TerminalHomeAck::Observe => true,
        TerminalHomeAck::Other {
            has_retained_receipt,
        } => has_retained_receipt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TerminalHomeRead<'a> {
    ReadAcknowledgement(&'a HomeVolumeRequest),
    CheckDispatch(&'a HomeVolumeRequest),
    ConfirmAbsentDispatch,
    Confirmed,
}

/// Keep both the exact original unbound Home route and the marker's absence check.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures terminal_home_read_result(kind, parent, pending, step),
))]
pub fn terminal_home_read<'a>(
    kind: MajorOpKind,
    parent: Option<TerminalHomeParent<'a>>,
    pending: bool,
) -> TerminalHomeRead<'a> {
    let Some(parent) = parent else {
        return TerminalHomeRead::ConfirmAbsentDispatch;
    };
    if parent.released || parent.has_receipt || parent.has_native_pool {
        return TerminalHomeRead::Confirmed;
    }
    if pending && matches!(kind, MajorOpKind::ProvisionSandbox) {
        TerminalHomeRead::ReadAcknowledgement(parent.request)
    } else {
        TerminalHomeRead::CheckDispatch(parent.request)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TerminalHomeParent<'a> {
    pub request: &'a HomeVolumeRequest,
    pub released: bool,
    pub has_receipt: bool,
    pub has_native_pool: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalHomeDispatch {
    Absent,
    Exact,
    Other,
}

/// Only the original marker supports pending work. A released Home requires no marker.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures terminal_home_dispatch_result(pending, stored, valid),
))]
pub fn terminal_home_dispatch_matches(pending: bool, stored: TerminalHomeDispatch) -> bool {
    match (pending, stored) {
        (true, TerminalHomeDispatch::Exact) | (false, TerminalHomeDispatch::Absent) => true,
        _ => false,
    }
}
