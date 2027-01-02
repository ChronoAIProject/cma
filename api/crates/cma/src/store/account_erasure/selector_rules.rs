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

#[cfg_attr(verus_keep_ghost, verus_spec(participates =>
    ensures account_residue_rule_participation_rule(rule, indexed, indexed_pass, participates),
))]
pub fn residue_rule_participates(rule: Erasure, indexed: bool, indexed_pass: bool) -> bool {
    indexed == indexed_pass
        && (destructive_selector(rule)
            || matches!(rule, Erasure::ProvenAbsent(_) | Erasure::ProvenAbsentJson(_)))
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SelectorIdentity {
    Subject,
    Inventory,
    Shares,
    ExecutionDigests,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SelectorKeyRead {
    Subject,
    Prefix(&'static str),
    RequestLimit {
        subject_prefix: &'static str,
        tiers: [&'static str; 3],
    },
    Skip,
}

/// Keep stored subject keys and all request-limit tiers on their catalog paths.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures erasure_selector_key_read_rule(rule, read)))]
pub fn selector_key_read(rule: KeyRule) -> SelectorKeyRead {
    match rule {
        KeyRule::Subject => SelectorKeyRead::Subject,
        KeyRule::SubjectPrefix(prefix) => SelectorKeyRead::Prefix(prefix),
        KeyRule::RequestLimit => SelectorKeyRead::RequestLimit {
            subject_prefix: "subject:",
            tiers: ["default", "create", "input"],
        },
        KeyRule::VisitorDay => SelectorKeyRead::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SelectorRead {
    ScalarSubject(&'static [&'static str]),
    ScalarInventory(InventorySet, &'static [&'static str]),
    SubjectReferences(&'static [&'static str]),
    LinkedKey(InventorySet, &'static str),
    OwnerKey(KeyRule),
    VisitorDay,
    Absence(&'static [&'static str], [Option<SelectorIdentity>; 4]),
    SerializedAbsence(&'static [&'static str], [Option<SelectorIdentity>; 4]),
    Activity(&'static str, &'static str, &'static str, &'static str),
    Documents(&'static [&'static str]),
    Profiles(&'static str, &'static [&'static str], [InventorySet; 3]),
    Diagnostic(&'static str, &'static str, &'static str, InventorySet),
    Settings,
    Forward,
    Skip,
}

/// Select the exact observations authorized by the collection catalog.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures erasure_selector_read_rule(rule, read)))]
pub fn selector_read(rule: Erasure) -> SelectorRead {
    match rule {
        Erasure::Owner(paths) => SelectorRead::ScalarSubject(paths),
        Erasure::Linked(set, paths) => SelectorRead::ScalarInventory(set, paths),
        Erasure::LinkedKey(set, prefix) => SelectorRead::LinkedKey(set, prefix),
        Erasure::OwnerKey(KeyRule::VisitorDay) => SelectorRead::VisitorDay,
        Erasure::OwnerKey(key) => SelectorRead::OwnerKey(key),
        Erasure::ProvenAbsent(paths) => SelectorRead::Absence(paths, [
            Some(SelectorIdentity::Subject),
            Some(SelectorIdentity::Inventory),
            Some(SelectorIdentity::Shares),
            None,
        ]),
        Erasure::ProvenAbsentJson(fields) => SelectorRead::SerializedAbsence(fields, [
            Some(SelectorIdentity::Subject),
            Some(SelectorIdentity::Inventory),
            Some(SelectorIdentity::Shares),
            Some(SelectorIdentity::ExecutionDigests),
        ]),
        Erasure::Reference(ReferenceRule::ActivityTargets) => {
            SelectorRead::Activity("record.target", "kind", "id", "subject")
        }
        Erasure::Reference(ReferenceRule::Documents) => SelectorRead::Documents(&[
            "recipient_subjects",
            "record.shares.subject",
            "record.comments.author_subject",
            "audit.shares.subject",
            "audit.comments.author_subject",
        ]),
        Erasure::Reference(ReferenceRule::Shares) => SelectorRead::SubjectReferences(&[
            "accepted_subjects",
            "record.link.accepted_subjects",
            "record.link.audience.subjects",
        ]),
        Erasure::Reference(ReferenceRule::TriggerRevisions) => SelectorRead::SubjectReferences(&["owner"]),
        Erasure::Reference(ReferenceRule::Profiles) => SelectorRead::Profiles(
            "owner",
            &["_id", "profile_id"],
            [
                InventorySet::AgentProfiles,
                InventorySet::WorkspaceProfiles,
                InventorySet::SandboxProfiles,
            ],
        ),
        Erasure::Reference(ReferenceRule::DiagnosticBindings) => SelectorRead::Diagnostic(
            "diagnostic:",
            "record.owner_subject",
            "record.sandbox_id",
            InventorySet::Sandboxes,
        ),
        Erasure::Reference(ReferenceRule::PlatformSettings) => SelectorRead::Settings,
        Erasure::Reference(ReferenceRule::ShareReceipts | ReferenceRule::LogGates | ReferenceRule::Identities) => {
            SelectorRead::Forward
        }
        _ => SelectorRead::Skip,
    }
}

/// A complete scalar activity target must name this subject with the subject kind.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures erasure_scalar_activity_target_rule(observed, expected_kind, subject, found)))]
pub fn selector_activity_target(
    observed: Option<(&str, &str)>,
    expected_kind: &str,
    subject: &str,
) -> bool {
    match observed {
        Some((kind, id)) => kind == expected_kind && id == subject,
        None => false,
    }
}

/// Match any exact observed text against the complete applicable set of identities.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures erasure_selector_overlap_rule(observed@, identities@, found)))]
pub fn selector_names_overlap(observed: &[&str], identities: &[&str]) -> bool {
    let mut row = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant row <= observed.len(),
            forall |i: int, j: int| 0 <= i < row && 0 <= j < identities.len() ==>
                (#[trigger] observed@[i])@ != (#[trigger] identities@[j])@,
        decreases observed.len() - row,
    ))]
    while row < observed.len() {
        let mut owner = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant row < observed.len(), owner <= identities.len(),
                forall |i: int, j: int| 0 <= i < row && 0 <= j < identities.len() ==>
                    (#[trigger] observed@[i])@ != (#[trigger] identities@[j])@,
                forall |j: int| 0 <= j < owner ==> observed@[row as int]@ != (#[trigger] identities@[j])@,
            decreases identities.len() - owner,
        ))]
        while owner < identities.len() {
            if observed[row] == identities[owner] {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(erasure_selector_overlap_rule(observed@, identities@, true)) by {
                        assert(observed@[row as int]@ == identities@[owner as int]@);
                    }
                }
                return true;
            }
            owner += 1;
        }
        row += 1;
    }
    false
}

/// A scalar stored key must begin with a complete observed prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures erasure_selector_prefix_rule(key, prefixes@, found)))]
pub fn selector_key_prefixes(key: Option<&str>, prefixes: &[&str]) -> bool {
    let Some(stored_key) = key else {
        return false;
    };
    let bytes = stored_key.as_bytes();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefixes.len(), bytes@ == stored_key.spec_bytes(), key == Some(stored_key),
            forall |i: int| 0 <= i < index ==> !selector_prefix_of(#[trigger] prefixes@[i].spec_bytes(), bytes@),
        decreases prefixes.len() - index,
    ))]
    while index < prefixes.len() {
        let prefix = prefixes[index].as_bytes();
        if prefix.len() <= bytes.len() {
            let mut offset = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant offset <= prefix.len() <= bytes.len(), index < prefixes.len(),
                    key == Some(stored_key),
                    prefix@ == prefixes@[index as int].spec_bytes(), bytes@ == stored_key.spec_bytes(),
                    forall |i: int| 0 <= i < offset ==> (#[trigger] prefix@[i]) == bytes@[i],
                decreases prefix.len() - offset,
            ))]
            while offset < prefix.len() && prefix[offset] == bytes[offset] {
                offset += 1;
            }
            if offset == prefix.len() {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(selector_prefix_of(prefix@, bytes@));
                    assert(exists |i: int| 0 <= i < prefixes@.len()
                        && selector_prefix_of(#[trigger] prefixes@[i].spec_bytes(), bytes@)) by {
                        assert(prefixes@[index as int].spec_bytes() == prefix@);
                    }
                    assert(erasure_selector_prefix_rule(key, prefixes@, true));
                }
                return true;
            }
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!selector_prefix_of(prefix@, bytes@)) by {
                    assert(prefix@[offset as int] != bytes@[offset as int]);
                }
            }
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JoinedSelector {
    Document { named: bool, comment_receipt: bool },
    Profile { owner: bool, retained_id: bool },
    Diagnostic { typed_key: bool, owner: bool, sandbox: bool },
    VisitorDay { day: Option<u64>, exact_subject: bool },
}

/// Combine the actual observations required by each specialized selector.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures erasure_selector_join_rule(observed, found)))]
pub fn selector_join(observed: JoinedSelector) -> bool {
    match observed {
        JoinedSelector::Document { named, comment_receipt } => named || comment_receipt,
        JoinedSelector::Profile { owner, retained_id } => owner || retained_id,
        JoinedSelector::Diagnostic { typed_key, owner, sandbox } => typed_key && (owner || sandbox),
        JoinedSelector::VisitorDay { day, exact_subject } => day.is_some() && exact_subject,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SerializedSelectorField<'a> {
    Missing,
    Unreadable,
    Decoded(Vec<&'a str>),
}

/// A malformed present field or any matching decoded field prevents proving absence.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures erasure_selector_serialized_rule(fields@, identities@, found)))]
pub fn selector_serialized_residue(fields: &[SerializedSelectorField<'_>], identities: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |i: int| 0 <= i < index ==> selector_field_identity_result(#[trigger] fields@[i], identities@, false),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let found = match &fields[index] {
            SerializedSelectorField::Missing => false,
            SerializedSelectorField::Unreadable => true,
            SerializedSelectorField::Decoded(leaves) => selector_names_overlap(leaves.as_slice(), identities),
        };
        if found {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(erasure_selector_serialized_rule(fields@, identities@, true)) by {
                    assert(selector_field_identity_result(fields@[index as int], identities@, true));
                }
            }
            return true;
        }
        index += 1;
    }
    false
}
