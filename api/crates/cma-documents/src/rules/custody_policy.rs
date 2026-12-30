use super::{checked_source, DocumentError, DocumentSourceReservation};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReclaimDocument<T> {
    Absent,
    Live { row: T, owner_hash: String },
    Audit { owner_hash: String },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReclaimDocumentPlan<T> {
    Return(Option<T>),
    ReadTerminal,
}

/// Rule — A matching live row is retained. A matching deletion audit needs its terminal obligation before reclaiming.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaim_document_plan_result(source, observed, result)))]
pub fn reclaim_document_plan<T>(
    source: &DocumentSourceReservation,
    observed: ReclaimDocument<T>,
) -> Result<ReclaimDocumentPlan<T>, DocumentError> {
    match observed {
        ReclaimDocument::Absent => Ok(ReclaimDocumentPlan::Return(None)),
        ReclaimDocument::Live { row, owner_hash }
            if owner_hash.as_str() == source.owner_hash.as_str() =>
        {
            Ok(ReclaimDocumentPlan::Return(Some(row)))
        }
        ReclaimDocument::Audit { owner_hash }
            if owner_hash.as_str() == source.owner_hash.as_str() =>
        {
            Ok(ReclaimDocumentPlan::ReadTerminal)
        }
        _ => Err(DocumentError::Corrupt),
    }
}

/// Rule — The audit can stand for an absent live document only with terminal deletion evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_reclaim_terminal_result(terminal, result)))]
pub fn require_reclaim_terminal(terminal: bool) -> Result<(), DocumentError> {
    if terminal {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Only a valid reservation for the exact number of submitted bytes can reach storage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_source_admission_result(source, bytes@, result)))]
pub fn upload_source_admission(
    source: &DocumentSourceReservation,
    bytes: &[u8],
) -> Result<(), DocumentError> {
    checked_source(source)?;
    if source.bytes == bytes.len() as u64 {
        Ok(())
    } else {
        Err(DocumentError::Invalid)
    }
}
