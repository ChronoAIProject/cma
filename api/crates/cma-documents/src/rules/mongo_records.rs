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

/// Typed BSON observations for the scalar fields copied out of a stored document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DocumentEnvelopeScalars<'a> {
    pub id: Option<&'a str>,
    pub version: Option<i64>,
    pub owner: Option<&'a str>,
    pub revision: Option<i64>,
    pub title: Option<&'a str>,
}

/// Rule — Require each scalar value and both foreign BSON comparisons.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures document_envelope_values_result(stored, expected, recipients, embedded, result)
))]
pub fn document_envelope_values(
    stored: DocumentEnvelopeScalars<'_>,
    expected: DocumentEnvelopeScalars<'_>,
    recipients: bool,
    embedded: bool,
) -> Result<(), DocumentError> {
    document_envelope([
        matches!((stored.id, expected.id), (Some(left), Some(right)) if left == right),
        matches!((stored.version, expected.version), (Some(left), Some(right)) if left == right),
        matches!((stored.owner, expected.owner), (Some(left), Some(right)) if left == right),
        matches!((stored.revision, expected.revision), (Some(left), Some(right)) if left == right),
        matches!((stored.title, expected.title), (Some(left), Some(right)) if left == right),
        recipients,
        embedded,
    ])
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
pub struct BaselineSelectors<'a> {
    pub id: &'static str,
    pub pending_phase: &'static str,
    pub ready_phase: &'static str,
    pub activation: &'a str,
    pub inventory: &'a str,
    pub inventory_exists: bool,
    pub count_limit: u64,
    pub complete_rows: i64,
}

/// Rule — Prepare and promote the exact activation and inventory. Progress applies only to the
/// preparing inventory. Count up to two extra rows so a mismatch is distinct from a complete ledger.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_selectors_result(activation, inventory, total, result)))]
pub fn baseline_selectors<'a>(
    activation: &'a str,
    inventory: &'a str,
    total: usize,
) -> BaselineSelectors<'a> {
    BaselineSelectors {
        id: "activation",
        pending_phase: "preparing",
        ready_phase: "ready",
        activation,
        inventory,
        inventory_exists: false,
        count_limit: (total as u64).saturating_add(2),
        complete_rows: total as i64,
    }
}
