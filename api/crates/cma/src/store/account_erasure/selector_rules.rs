//! The persisted catalog's selector kinds and their deletion meaning.

use super::inventory_set::InventorySet;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selector_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyRule {
    Subject,
    SubjectPrefix(&'static str),
    VisitorDay,
    RequestLimit,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferenceRule {
    Shares,
    Documents,
    TriggerRevisions,
    ActivityTargets,
    ShareReceipts,
    PlatformSettings,
    LogGates,
    Profiles,
    Identities,
    DiagnosticBindings,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Erasure {
    Owner(&'static [&'static str]),
    Linked(InventorySet, &'static [&'static str]),
    LinkedKey(InventorySet, &'static str),
    OwnerKey(KeyRule),
    Reference(ReferenceRule),
    Custody(&'static [&'static str]),
    Sealed,
    ObjectAccounting,
    Retained(&'static str),
    Global,
    ProvenAbsent(&'static [&'static str]),
    /// Fail-closed for stores that keep identities inside serialized JSON:
    /// any string in these top-level JSON fields naming the subject or one of
    /// its erased resources, or an unreadable value, blocks erasure.
    ProvenAbsentJson(&'static [&'static str]),
}

/// Only the catalog's deletion selectors can take the destructive path.
#[cfg_attr(verus_keep_ghost, verus_spec(delete => ensures erasure_selector_destructive_rule(rule, delete)))]
pub fn destructive_selector(rule: Erasure) -> bool {
    matches!(
        rule,
        Erasure::Owner(_)
            | Erasure::Linked(..)
            | Erasure::LinkedKey(..)
            | Erasure::OwnerKey(_)
            | Erasure::Reference(ReferenceRule::ActivityTargets | ReferenceRule::DiagnosticBindings)
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptAuthorRead {
    pub receipts: [&'static str; 2],
    pub author: &'static str,
}

/// Read comment authors from both receipt trees and only from their comment outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures erasure_receipt_author_read_rule(read)))]
pub fn receipt_author_read() -> ReceiptAuthorRead {
    ReceiptAuthorRead {
        receipts: ["record.receipts", "audit.receipts"],
        author: "outcome.comment.author_subject",
    }
}

/// Check all observed comment authors for the exact subject.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures erasure_receipt_author_match_rule(authors@, subject, found)))]
pub fn receipt_author_matches(authors: &[&str], subject: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= authors.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] authors@[i]@ != subject@,
        decreases authors.len() - index,
    ))]
    while index < authors.len() {
        if authors[index] == subject {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(erasure_receipt_author_match_rule(authors@, subject, true)) by {
                    assert(authors@[index as int]@ == subject@);
                }
            }
            return true;
        }
        index += 1;
    }
    false
}
