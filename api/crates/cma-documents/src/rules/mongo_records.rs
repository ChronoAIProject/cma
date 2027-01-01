//! The Document BSON envelope and initial quota ledger plans.

use super::{DocumentError, DocumentShare};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_records_spec.rs");

/// Rule — Persist exactly the nonnegative revisions that BSON i64 can represent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bson_revision_result(revision, result)))]
pub fn bson_revision(revision: u64) -> Result<i64, DocumentError> {
    if revision > i64::MAX as u64 {
        Err(DocumentError::Corrupt)
    } else {
        Ok(revision as i64)
    }
}

/// Rule — Every current share supplies exactly one indexed recipient in its original position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recipient_index_result(shares@, result@)))]
pub fn recipient_index(shares: &[DocumentShare]) -> Vec<String> {
    let mut recipients = Vec::with_capacity(shares.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= shares.len(), recipients.len() == index,
            forall|i: int| 0 <= i < index ==> #[trigger] recipients@[i]@ == shares@[i].subject@,
        decreases shares.len() - index,
    ))]
    while index < shares.len() {
        recipients.push(shares[index].subject.clone());
        index += 1;
    }
    recipients
}

/// Rule — Decode checks the seven original indexed fields, allowing other BSON keys.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_envelope_keys_result(result)))]
pub fn document_envelope_keys() -> [&'static str; 7] {
    [
        "_id",
        "document_schema_version",
        "owner_subject",
        "revision",
        "title_search",
        "recipient_subjects",
        "record",
    ]
}

/// Rule — A missing or unequal expected envelope field makes the record corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_envelope_result(matches, result)))]
pub fn document_envelope(matches: [bool; 7]) -> Result<(), DocumentError> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= index <= 7, forall|i: int| 0 <= i < index ==> #[trigger] matches@[i],
        decreases 7 - index,
    ))]
    while index < 7 {
        if !matches[index] {
            return Err(DocumentError::Corrupt);
        }
        index += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadDocument {
    Absent,
    DecodeLive,
}

/// Rule — Tombstones are hidden. A corrupt tombstone stops before live decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_read_result(row, result)))]
pub fn document_read(
    row: Option<Result<bool, DocumentError>>,
) -> Result<ReadDocument, DocumentError> {
    match row {
        None | Some(Ok(true)) => Ok(ReadDocument::Absent),
        Some(Ok(false)) => Ok(ReadDocument::DecodeLive),
        Some(Err(error)) => Err(error),
    }
}

/// Rule — Only the original live row may reach its decoder. A missing or tombstoned row has
/// no live payload, and a tombstone decoding error is returned before considering that payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_live_row_result(observed, result)))]
pub fn document_live_row<T>(
    observed: Option<(T, Result<bool, DocumentError>)>,
) -> Result<Option<T>, DocumentError> {
    match observed {
        Some((row, state)) => {
            let tombstone = match state {
                Ok(true) => Ok(Some(())),
                Ok(false) => Ok(None),
                Err(error) => Err(error),
            };
            if super::live_document_row(tombstone)? {
                Ok(Some(row))
            } else {
                Ok(None)
            }
        }
        None => Ok(None),
    }
}
