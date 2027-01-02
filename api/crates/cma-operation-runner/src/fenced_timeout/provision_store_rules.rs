//! Qualify the original cold Create bootstrap receipt and Home dispatch read.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_store_rules_spec.rs");

/// The bootstrap receipt binds the original effect key and current writer.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures cold_publication_receipt_result(kind, current_fence, original_key, reply_fence, reply_key, accepted),
))]
pub fn cold_publication_receipt_matches(
    kind: MajorOpKind,
    current_fence: u64,
    original_key: &str,
    reply_fence: u64,
    reply_key: &str,
) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox)
        && reply_fence == current_fence
        && reply_key == original_key
}

/// Matching the complete BSON marker identifies its persisted dispatch format.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ColdHomeMarker {
    Other,
    Legacy,
    SingleSend,
}

/// Observations made in order during an independent Home acknowledgement read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdHomeAck {
    Absent,
    Stored,
    Decoded,
    Qualified(bool),
}

/// The exact next read or outcome after the Home grant has already been used.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeReplay {
    Conflict,
    Observe,
    Decode,
    VerifyOriginal,
    Accept,
}

/// A legacy marker can be observed but cannot authorize a saved acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures cold_home_replay_result(marker, acknowledgement, route),
))]
pub fn cold_home_replay(marker: ColdHomeMarker, acknowledgement: ColdHomeAck) -> ColdHomeReplay {
    match (marker, acknowledgement) {
        (ColdHomeMarker::Other, _) => ColdHomeReplay::Conflict,
        (_, ColdHomeAck::Absent) => ColdHomeReplay::Observe,
        (_, ColdHomeAck::Stored) => ColdHomeReplay::Decode,
        (ColdHomeMarker::SingleSend, ColdHomeAck::Decoded) => ColdHomeReplay::VerifyOriginal,
        (ColdHomeMarker::SingleSend, ColdHomeAck::Qualified(true)) => ColdHomeReplay::Accept,
        _ => ColdHomeReplay::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdHomeGrantObservation<Row> {
    Phase(OpExecPhase),
    WriteMatched(u64),
    Read(Option<Row>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeGrant<Row> {
    Conflict,
    Write,
    First,
    ReadExisting,
    NoGrant,
    Replay(Row),
}

/// A matched grant is the only route that can send the Home request.
#[cfg_attr(verus_keep_ghost, verus_spec(grant =>
    ensures cold_home_grant_result(observed, grant),
))]
pub fn cold_home_grant<Row>(observed: ColdHomeGrantObservation<Row>) -> ColdHomeGrant<Row> {
    match observed {
        ColdHomeGrantObservation::Phase(OpExecPhase::Executing) => ColdHomeGrant::Write,
        ColdHomeGrantObservation::Phase(_) => ColdHomeGrant::Conflict,
        ColdHomeGrantObservation::WriteMatched(1) => ColdHomeGrant::First,
        ColdHomeGrantObservation::WriteMatched(_) => ColdHomeGrant::ReadExisting,
        ColdHomeGrantObservation::Read(Some(row)) => ColdHomeGrant::Replay(row),
        ColdHomeGrantObservation::Read(None) => ColdHomeGrant::NoGrant,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdHomeAckObservation {
    WriteMatched(u64),
    CustodyFound(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdHomeAckWrite {
    Retained,
    ReadCustody,
    Conflict,
    Superseded,
}

/// A write miss distinguishes a conflicting acknowledgement from lost custody.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures cold_home_ack_write_result(observed, route),
))]
pub fn cold_home_ack_write(observed: ColdHomeAckObservation) -> ColdHomeAckWrite {
    match observed {
        ColdHomeAckObservation::WriteMatched(1) => ColdHomeAckWrite::Retained,
        ColdHomeAckObservation::WriteMatched(_) => ColdHomeAckWrite::ReadCustody,
        ColdHomeAckObservation::CustodyFound(true) => ColdHomeAckWrite::Conflict,
        ColdHomeAckObservation::CustodyFound(false) => ColdHomeAckWrite::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdRosterObservation<P, A> {
    Revisions(Option<P>),
    Slot(usize),
    Admissions(Vec<A>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdRosterAction<P, A> {
    Build(P),
    UseSlot(u16),
    Publish(Vec<A>),
    Refuse,
}

/// Admit every original pinned revision in slot order before publishing.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures cold_roster_publication_result(declared, observed, action),
))]
pub fn cold_roster_publication<P, A>(
    declared: usize,
    observed: ColdRosterObservation<P, A>,
) -> ColdRosterAction<P, A> {
    match observed {
        ColdRosterObservation::Revisions(Some(pinned)) => ColdRosterAction::Build(pinned),
        ColdRosterObservation::Revisions(None) if declared == 0 => {
            ColdRosterAction::Publish(Vec::new())
        }
        ColdRosterObservation::Slot(index) if index <= u16::MAX as usize => {
            ColdRosterAction::UseSlot(index as u16)
        }
        ColdRosterObservation::Admissions(admissions) if admissions.len() == declared => {
            ColdRosterAction::Publish(admissions)
        }
        _ => ColdRosterAction::Refuse,
    }
}
