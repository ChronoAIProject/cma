//! Retained document reference edits made during account erasure.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reference_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentReference {
    Share,
    Comment,
    ReceiptComment,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentReferenceEdit {
    Keep,
    Remove,
    ClearTextAndReplaceAuthor,
}

/// Shares and comments owned by a selected subject are removed. An audit receipt retains its slot with redacted content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_reference_edit_rule(reference, selected, result)))]
pub fn plan_document_reference(
    reference: DocumentReference,
    selected: bool,
) -> DocumentReferenceEdit {
    match (selected, reference) {
        (false, _) => DocumentReferenceEdit::Keep,
        (true, DocumentReference::Share | DocumentReference::Comment) => {
            DocumentReferenceEdit::Remove
        }
        (true, DocumentReference::ReceiptComment) => {
            DocumentReferenceEdit::ClearTextAndReplaceAuthor
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentRedactionWrite<T> {
    ReplaceAudit(T),
    CompareAndReplaceLive { expected: u64, next: u64 },
    RevisionExhausted,
}

/// A deleted document uses its original tombstone. A live write is conditional on the exact source revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_redaction_write_rule(tombstone, revision, result)))]
pub fn plan_document_redaction_write<T>(
    tombstone: Option<T>,
    revision: u64,
) -> DocumentRedactionWrite<T> {
    if let Some(audit) = tombstone {
        return DocumentRedactionWrite::ReplaceAudit(audit);
    }
    match revision.checked_add(1) {
        Some(next) => DocumentRedactionWrite::CompareAndReplaceLive {
            expected: revision,
            next,
        },
        None => DocumentRedactionWrite::RevisionExhausted,
    }
}
