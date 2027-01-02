//! Select the next read or exact acceptance of a claimed Delete receipt.

pub use cma_sandbox_domain::agent_transition::AgentRuntimeEffects;
use cma_sandbox_domain::{
    agent_transition::no_agent_runtime_effects, lease::LeaseObservation, status::AgentStatus,
};

use super::terminal_receipt::{
    DeleteReceiptEvidence, DeleteReceiptIdentity, DeleteReceiptMarker, DeleteReceiptNext,
    delete_receipt_marker, delete_receipt_next, delete_receipt_subject,
};
use crate::rules::effect_journal_is_empty;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_route_spec.rs");

/// Original observations supplied as receipt verification reaches each read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteReceiptRead<'a> {
    Subject {
        status: AgentStatus,
        deleted_at: Option<u64>,
        expected: DeleteReceiptIdentity<&'a str>,
        row: DeleteReceiptIdentity<Option<&'a str>>,
    },
    Stored {
        lease: Option<&'a LeaseObservation<'a>>,
        marker: Option<DeleteReceiptMarker<'a>>,
        revision: u64,
        kind: Option<Option<&'a str>>,
    },
    Finality {
        evidence: Option<DeleteReceiptEvidence<'a>>,
        agent: &'a str,
        fence: u64,
    },
    Journal {
        lifecycle_origin: bool,
        runtime: AgentRuntimeEffects,
        markers: &'a [bool],
        arrays: &'a [Option<usize>],
    },
    PurgeKey {
        received: &'a str,
        expected: &'a str,
    },
}

/// The read still owed, or the result for the claimed Delete receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteReceiptAction<'a> {
    ReadStored,
    ReadUndispatched,
    ReadOffline,
    DecodePurge,
    ReadJournal,
    DerivePurgeKey(&'a str),
    Refuse,
    Accept,
}

/// Rule — Check subject before stored custody, then original finality, and
/// accept a receiver key or undispatched journal only on exact evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures delete_receipt_read_result(read, action)))]
pub fn check_claimed_delete_receipt(read: DeleteReceiptRead<'_>) -> DeleteReceiptAction<'_> {
    use DeleteReceiptAction::*;

    match read {
        DeleteReceiptRead::Subject {
            status,
            deleted_at,
            expected,
            row,
        } => {
            if delete_receipt_subject(status, deleted_at, expected, row) {
                ReadStored
            } else {
                Refuse
            }
        }
        DeleteReceiptRead::Stored {
            lease,
            marker,
            revision,
            kind,
        } => {
            let (Some(lease), Some(marker), Some(kind)) = (lease, marker, kind) else {
                return Refuse;
            };
            if !delete_receipt_marker(lease, revision, marker) {
                return Refuse;
            }
            if matches!(kind, Some(kind) if kind == "undispatched") {
                ReadUndispatched
            } else if matches!(kind, Some(kind) if kind == "offline") {
                ReadOffline
            } else {
                DecodePurge
            }
        }
        DeleteReceiptRead::Finality {
            evidence,
            agent,
            fence,
        } => match evidence {
            Some(evidence) => match delete_receipt_next(evidence, agent, fence) {
                DeleteReceiptNext::Refuse => Refuse,
                DeleteReceiptNext::Accept => Accept,
                DeleteReceiptNext::VerifyEmptyJournal => ReadJournal,
                DeleteReceiptNext::VerifyPurgeKey(key) => DerivePurgeKey(key),
            },
            None => Refuse,
        },
        DeleteReceiptRead::Journal {
            lifecycle_origin,
            runtime,
            markers,
            arrays,
        } => {
            if no_agent_runtime_effects(lifecycle_origin, runtime)
                && effect_journal_is_empty(markers, arrays)
            {
                Accept
            } else {
                Refuse
            }
        }
        DeleteReceiptRead::PurgeKey { received, expected } => {
            if received == expected {
                Accept
            } else {
                Refuse
            }
        }
    }
}
