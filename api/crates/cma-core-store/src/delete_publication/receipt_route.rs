//! Select the next read or verify the complete claimed Delete receipt.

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

/// Expected terminal Agent and identity columns from the same snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteReceiptSubject<'a> {
    pub status: AgentStatus,
    pub deleted_at: Option<u64>,
    pub expected: DeleteReceiptIdentity<&'a str>,
    pub row: DeleteReceiptIdentity<Option<&'a str>>,
}

/// Parsed receipt columns. Missing finality and finality with no string tag differ.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteReceiptStored<'a> {
    pub lease: Option<&'a LeaseObservation<'a>>,
    pub marker: Option<DeleteReceiptMarker<'a>>,
    pub revision: u64,
    pub kind: Option<Option<&'a str>>,
}

/// The remaining observation taken only for the selected finality.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteReceiptCompletion<'a> {
    Offline,
    Journal {
        lifecycle_origin: bool,
        runtime: AgentRuntimeEffects,
        markers: &'a [bool],
        arrays: &'a [Option<usize>],
    },
    PurgeKey {
        expected: &'a str,
    },
}

/// Early stages request reads. Only a complete receipt can be accepted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteReceiptRead<'a> {
    Subject(DeleteReceiptSubject<'a>),
    Stored(DeleteReceiptStored<'a>),
    Finality {
        evidence: Option<DeleteReceiptEvidence<'a>>,
        agent: &'a str,
        fence: u64,
    },
    Complete {
        subject: DeleteReceiptSubject<'a>,
        stored: DeleteReceiptStored<'a>,
        evidence: DeleteReceiptEvidence<'a>,
        completion: DeleteReceiptCompletion<'a>,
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
    CheckOffline,
    ReadJournal,
    DerivePurgeKey(&'a str),
    Refuse,
    Accept,
}

/// Rule — Request receipt reads in order. Final acceptance binds the same
/// Deleted Agent, lease, settlement marker, decoded finality and extra evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures delete_receipt_read_result(read, action)))]
pub fn check_claimed_delete_receipt(read: DeleteReceiptRead<'_>) -> DeleteReceiptAction<'_> {
    use DeleteReceiptAction::*;

    match read {
        DeleteReceiptRead::Subject(subject) => {
            if delete_receipt_subject(
                subject.status,
                subject.deleted_at,
                subject.expected,
                subject.row,
            ) {
                ReadStored
            } else {
                Refuse
            }
        }
        DeleteReceiptRead::Stored(stored) => {
            let (Some(lease), Some(marker), Some(kind)) =
                (stored.lease, stored.marker, stored.kind)
            else {
                return Refuse;
            };
            if !delete_receipt_marker(lease, stored.revision, marker) {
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
                DeleteReceiptNext::Accept => CheckOffline,
                DeleteReceiptNext::VerifyEmptyJournal => ReadJournal,
                DeleteReceiptNext::VerifyPurgeKey(key) => DerivePurgeKey(key),
            },
            None => Refuse,
        },
        DeleteReceiptRead::Complete {
            subject,
            stored,
            evidence,
            completion,
        } => {
            if !delete_receipt_subject(
                subject.status,
                subject.deleted_at,
                subject.expected,
                subject.row,
            ) {
                return Refuse;
            }
            let (Some(lease), Some(marker), Some(kind)) =
                (stored.lease, stored.marker, stored.kind)
            else {
                return Refuse;
            };
            if !delete_receipt_marker(lease, stored.revision, marker) {
                return Refuse;
            }
            let undispatched = matches!(kind, Some(kind) if kind == "undispatched");
            let offline = matches!(kind, Some(kind) if kind == "offline");
            let next = delete_receipt_next(evidence, subject.expected.agent, lease.fence);
            match (next, completion) {
                (DeleteReceiptNext::Accept, DeleteReceiptCompletion::Offline) if offline => Accept,
                (
                    DeleteReceiptNext::VerifyEmptyJournal,
                    DeleteReceiptCompletion::Journal {
                        lifecycle_origin,
                        runtime,
                        markers,
                        arrays,
                    },
                ) if undispatched
                    && no_agent_runtime_effects(lifecycle_origin, runtime)
                    && effect_journal_is_empty(markers, arrays) =>
                {
                    Accept
                }
                (
                    DeleteReceiptNext::VerifyPurgeKey(received),
                    DeleteReceiptCompletion::PurgeKey { expected },
                ) if !undispatched && !offline && received == expected => Accept,
                _ => Refuse,
            }
        }
    }
}
