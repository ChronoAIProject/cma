use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn erasure_selector_destructive_rule(rule: Erasure, delete: bool) -> bool {
    delete == match rule {
        Erasure::Owner(_) | Erasure::Linked(..) | Erasure::LinkedKey(..) | Erasure::OwnerKey(_) => true,
        Erasure::Reference(reference) => reference is ActivityTargets || reference is DiagnosticBindings,
        _ => false,
    }
}

pub open spec fn account_residue_rule_participation_rule(
    rule: Erasure, indexed: bool, indexed_pass: bool, participates: bool,
) -> bool {
    participates <==> (indexed == indexed_pass && match rule {
        Erasure::ProvenAbsent(_) | Erasure::ProvenAbsentJson(_) => true,
        _ => erasure_selector_destructive_rule(rule, true),
    })
}

pub open spec fn erasure_receipt_author_read_rule(read: ReceiptAuthorRead) -> bool {
    read.receipts@[0]@ == "record.receipts"@
    && read.receipts@[1]@ == "audit.receipts"@
    && read.author@ == "outcome.comment.author_subject"@
}

pub open spec fn erasure_receipt_author_match_rule(authors: Seq<&str>, subject: &str, found: bool) -> bool {
    found == (exists |i: int| 0 <= i < authors.len() && #[trigger] authors[i]@ == subject@)
}

pub open spec fn erasure_selector_key_read_rule(rule: KeyRule, read: SelectorKeyRead) -> bool {
    match rule {
        KeyRule::Subject => read is Subject,
        KeyRule::SubjectPrefix(prefix) => read matches SelectorKeyRead::Prefix(p) && p@ == prefix@,
        KeyRule::RequestLimit => read matches SelectorKeyRead::RequestLimit { subject_prefix, tiers }
            && subject_prefix@ == "subject:"@ && tiers@ =~= seq!["default", "create", "input"],
        KeyRule::VisitorDay => read is Skip,
    }
}

pub open spec fn erasure_selector_read_rule(rule: Erasure, read: SelectorRead) -> bool {
    match rule {
        Erasure::Owner(paths) => read matches SelectorRead::ScalarSubject(p) && p@ =~= paths@,
        Erasure::Linked(set, paths) => read matches SelectorRead::ScalarInventory(s, p) && s == set && p@ =~= paths@,
        Erasure::LinkedKey(set, prefix) => read matches SelectorRead::LinkedKey(s, p) && s == set && p@ == prefix@,
        Erasure::OwnerKey(KeyRule::VisitorDay) => read is VisitorDay,
        Erasure::OwnerKey(key) => read matches SelectorRead::OwnerKey(observed) && observed == key,
        Erasure::ProvenAbsent(paths) => read matches SelectorRead::Absence(p, scope)
            && p@ =~= paths@ && scope@ =~= seq![
                Some(SelectorIdentity::Subject), Some(SelectorIdentity::Inventory),
                Some(SelectorIdentity::Shares), None,
            ],
        Erasure::ProvenAbsentJson(fields) => read matches SelectorRead::SerializedAbsence(p, scope)
            && p@ =~= fields@ && scope@ =~= seq![
                Some(SelectorIdentity::Subject), Some(SelectorIdentity::Inventory),
                Some(SelectorIdentity::Shares), Some(SelectorIdentity::ExecutionDigests),
            ],
        Erasure::Reference(ReferenceRule::ActivityTargets) =>
            read matches SelectorRead::Activity(target, kind, id, expected)
                && target@ == "record.target"@ && kind@ == "kind"@ && id@ == "id"@ && expected@ == "subject"@,
        Erasure::Reference(ReferenceRule::Documents) =>
            read matches SelectorRead::Documents(paths) && paths@ =~= seq![
                "recipient_subjects", "record.shares.subject", "record.comments.author_subject",
                "audit.shares.subject", "audit.comments.author_subject",
            ],
        Erasure::Reference(ReferenceRule::Shares) =>
            read matches SelectorRead::SubjectReferences(paths) && paths@ =~= seq![
                "accepted_subjects", "record.link.accepted_subjects", "record.link.audience.subjects",
            ],
        Erasure::Reference(ReferenceRule::TriggerRevisions) =>
            read matches SelectorRead::SubjectReferences(paths) && paths@ =~= seq!["owner"],
        Erasure::Reference(ReferenceRule::Profiles) =>
            read matches SelectorRead::Profiles(owner, ids, sets) && owner@ == "owner"@
                && ids@ =~= seq!["_id", "profile_id"] && sets@ =~= seq![
                    InventorySet::AgentProfiles, InventorySet::WorkspaceProfiles, InventorySet::SandboxProfiles,
                ],
        Erasure::Reference(ReferenceRule::DiagnosticBindings) =>
            read matches SelectorRead::Diagnostic(prefix, owner, sandbox, set) && prefix@ == "diagnostic:"@
                && owner@ == "record.owner_subject"@ && sandbox@ == "record.sandbox_id"@ && set is Sandboxes,
        Erasure::Reference(ReferenceRule::PlatformSettings) => read is Settings,
        Erasure::Reference(ReferenceRule::ShareReceipts | ReferenceRule::LogGates | ReferenceRule::Identities) => read is Forward,
        _ => read is Skip,
    }
}

pub open spec fn erasure_scalar_activity_target_rule(
    observed: Option<(&str, &str)>, expected_kind: &str, subject: &str, found: bool,
) -> bool {
    found == match observed {
        Some((kind, id)) => kind@ == expected_kind@ && id@ == subject@,
        None => false,
    }
}

pub open spec fn erasure_selector_overlap_rule(observed: Seq<&str>, identities: Seq<&str>, found: bool) -> bool {
    found == (exists |i: int, j: int| 0 <= i < observed.len() && 0 <= j < identities.len()
        && (#[trigger] observed[i])@ == (#[trigger] identities[j])@)
}

pub open spec fn selector_prefix_of(prefix: Seq<u8>, key: Seq<u8>) -> bool {
    prefix.len() <= key.len()
        && forall |i: int| 0 <= i < prefix.len() ==> (#[trigger] prefix[i]) == key[i]
}

pub open spec fn erasure_selector_prefix_rule(key: Option<&str>, prefixes: Seq<&str>, found: bool) -> bool {
    match key {
        None => !found,
        Some(key) => found == (exists |i: int| 0 <= i < prefixes.len()
            && selector_prefix_of(#[trigger] prefixes[i].spec_bytes(), key.spec_bytes())),
    }
}

pub open spec fn erasure_selector_join_rule(observed: JoinedSelector, found: bool) -> bool {
    found == match observed {
        JoinedSelector::Document { named, comment_receipt } => named || comment_receipt,
        JoinedSelector::Profile { owner, retained_id } => owner || retained_id,
        JoinedSelector::Diagnostic { typed_key, owner, sandbox } => typed_key && (owner || sandbox),
        JoinedSelector::VisitorDay { day, exact_subject } => day is Some && exact_subject,
    }
}

pub open spec fn selector_field_identity_result(
    field: SerializedSelectorField<'_>, identities: Seq<&str>, found: bool,
) -> bool {
    match field {
        SerializedSelectorField::Missing => !found,
        SerializedSelectorField::Unreadable => found,
        SerializedSelectorField::Decoded(leaves) => erasure_selector_overlap_rule(leaves@, identities, found),
    }
}

pub open spec fn erasure_selector_serialized_rule(
    fields: Seq<SerializedSelectorField<'_>>, identities: Seq<&str>, found: bool,
) -> bool {
    if found {
        exists |i: int| 0 <= i < fields.len() && selector_field_identity_result(#[trigger] fields[i], identities, true)
    } else {
        forall |i: int| 0 <= i < fields.len() ==> selector_field_identity_result(#[trigger] fields[i], identities, false)
    }
}

}
