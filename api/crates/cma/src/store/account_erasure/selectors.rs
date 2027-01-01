//! Literal selectors shared by indexed batches and the multi-subject scanner.
use super::{
    catalog::{Erasure, InventorySet as Set, KeyRule},
    context::Context,
    selector_rules::{
        receipt_author_matches, receipt_author_read, selector_activity_target, selector_join,
        selector_key_prefixes, selector_key_read, selector_names_overlap, selector_read,
        selector_serialized_residue, JoinedSelector, SelectorIdentity, SelectorKeyRead,
        SelectorRead, SerializedSelectorField,
    },
};
use mongodb::bson::{Bson, Document};

pub(super) fn strings<'a>(row: &'a Document, path: &str) -> Vec<&'a str> {
    fn visit<'a>(value: &'a Bson, parts: &[&str], out: &mut Vec<&'a str>) {
        match value {
            Bson::Array(values) => {
                for value in values {
                    visit(value, parts, out)
                }
            }
            Bson::Document(row) if !parts.is_empty() => {
                if let Some(value) = row.get(parts[0]) {
                    visit(value, &parts[1..], out)
                }
            }
            Bson::String(value) if parts.is_empty() => out.push(value),
            _ => {}
        }
    }
    let parts: Vec<_> = path.split('.').collect();
    let mut out = vec![];
    if let Some(value) = row.get(parts[0]) {
        visit(value, &parts[1..], &mut out)
    }
    out
}
pub(super) fn regex(value: &str) -> String {
    value
        .chars()
        .flat_map(|ch| {
            if ".^$*+?()[]{}|\\".contains(ch) {
                vec!['\\', ch]
            } else {
                vec![ch]
            }
        })
        .collect()
}
// formal: core — Render the subject and tiers supplied by the checked key plan. | String formatting and document digest | Hash the original subject bytes with the supplied prefix and render every tier in order. | store::account_erasure::selector_rules::selector_key_read
pub(super) fn keys(context: &Context, rule: KeyRule) -> Vec<String> {
    match selector_key_read(rule) {
        SelectorKeyRead::Subject => vec![context.subject.clone()],
        SelectorKeyRead::Prefix(prefix) => vec![format!("{prefix}{}", context.subject)],
        SelectorKeyRead::RequestLimit {
            subject_prefix,
            tiers,
        } => {
            let hash = layer2_core::document_artifacts::digest(
                format!("{subject_prefix}{}", context.subject).as_bytes(),
            );
            tiers.map(|tier| format!("{tier}:{hash}")).into()
        }
        SelectorKeyRead::Skip => vec![],
    }
}
// formal: core — Follow the catalog's checked read plan and give the observed BSON identities and field results to the selector rules. | BSON, JSON and stored keys | Read every field and inventory named by the plan. Keep scalar keys, nested string arrays, unreadable serialized evidence and bounded receipt forwarding distinct. | store::account_erasure::selector_rules::selector_read
pub(super) fn matches(rule: Erasure, row: &Document, context: &Context) -> bool {
    let has = |paths: &[&str], identities: &[&str]| {
        let observed: Vec<_> = paths.iter().flat_map(|path| strings(row, path)).collect();
        selector_names_overlap(&observed, identities)
    };
    let scalar = |path: &str| super::context::value(row, path).and_then(Bson::as_str);
    let has_scalar = |paths: &[&str], identities: &[&str]| {
        let observed: Vec<_> = paths.iter().filter_map(|path| scalar(path)).collect();
        selector_names_overlap(&observed, identities)
    };
    let subject = [context.subject.as_str()];
    let inventory = |set| {
        context
            .sets
            .get(&set)
            .into_iter()
            .flatten()
            .map(String::as_str)
    };
    match selector_read(rule) {
        SelectorRead::ScalarSubject(paths) => has_scalar(paths, &subject),
        SelectorRead::ScalarInventory(set, paths) => {
            has_scalar(paths, &inventory(set).collect::<Vec<_>>())
        }
        SelectorRead::SubjectReferences(paths) => has(paths, &subject),
        SelectorRead::LinkedKey(set, prefix) => {
            let Some(key) = row.get_str("_id").ok() else {
                return false;
            };
            let prefixes: Vec<_> = inventory(set).map(|id| format!("{prefix}{id}:")).collect();
            let prefixes: Vec<_> = prefixes.iter().map(String::as_str).collect();
            selector_key_prefixes(Some(key), &prefixes)
        }
        SelectorRead::VisitorDay => {
            let position = row.get_str("_id").ok().and_then(|key| key.split_once(':'));
            selector_join(JoinedSelector::VisitorDay {
                day: position.and_then(|(day, _)| day.parse::<u64>().ok()),
                exact_subject: selector_names_overlap(
                    position.map(|(_, subject)| subject).as_slice(),
                    &subject,
                ),
            })
        }
        SelectorRead::OwnerKey(rule) => row.get_str("_id").is_ok_and(|id| {
            let keys = keys(context, rule);
            let key_refs: Vec<_> = keys.iter().map(String::as_str).collect();
            selector_names_overlap(&[id], &key_refs)
        }),
        SelectorRead::Absence(paths, scope) => has(paths, &absence_names(context, scope)),
        SelectorRead::SerializedAbsence(fields, scope) => {
            let names = absence_names(context, scope);
            enum ParsedField<'a> {
                Missing,
                Unreadable,
                Bson(&'a Bson),
                Json(serde_json::Value),
            }
            let parsed: Vec<_> = fields
                .iter()
                .map(|field| match row.get(*field) {
                    None => ParsedField::Missing,
                    Some(Bson::String(text)) => {
                        match serde_json::from_str::<serde_json::Value>(text) {
                            Ok(value) => ParsedField::Json(value),
                            Err(_) => ParsedField::Unreadable,
                        }
                    }
                    Some(value @ (Bson::Document(_) | Bson::Array(_))) => {
                        ParsedField::Bson(value)
                    }
                    Some(_) => ParsedField::Unreadable,
                })
                .collect();
            let observed: Vec<_> = parsed.iter().map(|field| {
                let mut leaves = Vec::new();
                match field {
                    ParsedField::Missing => return SerializedSelectorField::Missing,
                    ParsedField::Unreadable => return SerializedSelectorField::Unreadable,
                    ParsedField::Bson(value) => bson_string_leaves(value, &mut leaves),
                    ParsedField::Json(value) => json_string_leaves(value, &mut leaves),
                }
                SerializedSelectorField::Decoded(leaves)
            }).collect();
            selector_serialized_residue(&observed, &names)
        }
        SelectorRead::Activity(path, kind, id, expected_kind) => {
            let observed = super::context::value(row, path)
                .and_then(Bson::as_document)
                .and_then(|target| Some((target.get_str(kind).ok()?, target.get_str(id).ok()?)));
            selector_activity_target(observed, expected_kind, &context.subject)
        }
        SelectorRead::Documents(paths) => {
            let named = has(paths, &subject);
            selector_join(JoinedSelector::Document {
                named,
                comment_receipt: !named && receipt_author(row, &context.subject),
            })
        }
        SelectorRead::Profiles(owner, ids, sets) => {
            let retained: Vec<_> = sets.into_iter().flat_map(inventory).collect();
            selector_join(JoinedSelector::Profile {
                owner: has(&[owner], &subject),
                retained_id: has(ids, &retained),
            })
        }
        SelectorRead::Diagnostic(prefix, owner, sandbox, set) => {
            let sandboxes: Vec<_> = inventory(set).collect();
            selector_join(JoinedSelector::Diagnostic {
                typed_key: selector_key_prefixes(row.get_str("_id").ok(), &[prefix]),
                owner: selector_names_overlap(scalar(owner).as_slice(), &subject),
                sandbox: selector_names_overlap(scalar(sandbox).as_slice(), &sandboxes),
            })
        }
        SelectorRead::Settings => super::references::settings_mentions(
            row,
            &std::collections::BTreeSet::from([context.subject.clone()]),
        ),
        // The bounded receipt codecs perform the precise precheck after forwarding.
        SelectorRead::Forward => true,
        SelectorRead::Skip => false,
    }
}
// formal: core — Read each identity source named by the checked absence plan. | inventory and retained references | Preserve every stored ID of each requested source in plan order. | store::account_erasure::selector_rules::selector_read
fn absence_names(context: &Context, scope: [Option<SelectorIdentity>; 4]) -> Vec<&str> {
    let mut names = Vec::new();
    for source in scope.into_iter().flatten() {
        match source {
            SelectorIdentity::Subject => names.push(context.subject.as_str()),
            SelectorIdentity::Inventory => {
                names.extend(context.sets.values().flatten().map(String::as_str))
            }
            SelectorIdentity::Shares => names.extend(context.shares.iter().map(String::as_str)),
            SelectorIdentity::ExecutionDigests => {
                names.extend(context.execution_digests.iter().map(String::as_str))
            }
        }
    }
    names
}

// formal: core — Read the checked receipt trees and pass every observed comment author to the exact subject check. | BSON | Preserve document-only receipt trees and receipt rows, and read all actual author strings in each outcome. | store::account_erasure::selector_rules::receipt_author_matches
fn receipt_author(row: &Document, subject: &str) -> bool {
    let read = receipt_author_read();
    let authors: Vec<_> = read
        .receipts
        .into_iter()
        .filter_map(|path| super::context::value(row, path).and_then(Bson::as_document))
        .flat_map(Document::values)
        .filter_map(Bson::as_document)
        .flat_map(|receipt| strings(receipt, read.author))
        .collect();
    receipt_author_matches(&authors, subject)
}

pub(super) use super::selector_rules::destructive_selector as destructive;

pub(super) fn agents(contexts: &[Context]) -> std::collections::BTreeSet<String> {
    contexts
        .iter()
        .flat_map(|context| context.ids(Set::Agents))
        .collect()
}

/// In-memory vetoes cover every supported lineage field.
pub(super) const PROTECTION_PATHS: &[&str] = &[
    "_id",
    "sandbox_id",
    "record.sandbox_id",
    "record.requester.sandbox_id",
    "record.resources.sandbox_id",
    "agent_id",
    "record.agent_id",
    "record.scope.agent_id",
    "workspace_id",
    "worktree_id",
    "launch_id",
    "binding_id",
    "record.binding_id",
    "record.workspace_id",
    "record.worktree_id",
    "record.launch_id",
];

// formal: core — Project all string leaves of the actual BSON value. | BSON driver | Visit every array item and document value without deciding identity or absence. | store::account_erasure::selector_rules::selector_serialized_residue
fn bson_string_leaves<'a>(value: &'a Bson, leaves: &mut Vec<&'a str>) {
    match value {
        Bson::String(text) => leaves.push(text),
        Bson::Array(items) => {
            for item in items {
                bson_string_leaves(item, leaves);
            }
        }
        Bson::Document(row) => {
            for item in row.values() {
                bson_string_leaves(item, leaves);
            }
        }
        _ => {}
    }
}

// formal: core — Project all string leaves of the decoded JSON value. | serde_json | Visit every array item and object value without deciding identity or absence. | store::account_erasure::selector_rules::selector_serialized_residue
fn json_string_leaves<'a>(value: &'a serde_json::Value, leaves: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::String(text) => leaves.push(text),
        serde_json::Value::Array(items) => {
            for item in items {
                json_string_leaves(item, leaves);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values() {
                json_string_leaves(item, leaves);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod json_residue_tests {
    use super::*;
    use crate::store::account_erasure::catalog::ReferenceRule as Ref;
    use mongodb::bson::doc;

    #[test]
    fn catalog_distinguishes_destruction_from_reference_redaction() {
        assert!(destructive(Erasure::Reference(Ref::DiagnosticBindings)));
        assert!(destructive(Erasure::Reference(Ref::ActivityTargets)));
        assert!(!destructive(Erasure::Reference(Ref::Documents)));
    }

    #[test]
    fn a_comment_receipt_matches_the_exact_subject_in_either_tree() {
        for tree in ["record", "audit"] {
            let row = doc! {
                (tree): {"receipts": {
                    "other": {"outcome": {"comment": {"author_subject": "other"}}},
                    "misleading": {"outcome": {"author_subject": "stranger"}},
                    "last": {"outcome": {"comment": {"author_subject": "member"}}}
                }}
            };
            assert!(receipt_author(&row, "member"));
            assert!(!receipt_author(&row, "stranger"));
        }
        let malformed = doc! {"record": {"receipts": [
            {"outcome": {"comment": {"author_subject": "member"}}}
        ]}};
        assert!(!receipt_author(&malformed, "member"));
    }

    fn context() -> Context {
        let mut context = Context::default();
        context.subject = "subject-erased".into();
        context
            .sets
            .insert(Set::Sandboxes, ["sbx_erased".to_owned()].into());
        context.shares.insert("shr_erased".into());
        context.execution_digests.insert("d1gest".into());
        context
    }

    #[test]
    fn reference_selector_reads_the_catalog_paths_and_requires_the_joined_verdict() {
        let mut context = context();
        context
            .sets
            .insert(Set::SandboxProfiles, ["sbp_erased".to_owned()].into());
        let activity = Erasure::Reference(Ref::ActivityTargets);
        assert!(matches(
            activity,
            &doc! {"record":{"target":{"kind":"subject","id":"subject-erased"}}},
            &context
        ));
        assert!(!matches(
            activity,
            &doc! {"record":{"target":{"kind":"resource","id":"subject-erased"}}},
            &context
        ));
        assert!(matches(
            Erasure::Reference(Ref::Documents),
            &doc! {"audit":{"receipts":{"result":{"outcome":{"comment":{"author_subject":"subject-erased"}}}}}},
            &context
        ));
        let diagnostic = Erasure::Reference(Ref::DiagnosticBindings);
        assert!(!matches(
            diagnostic,
            &doc! {"_id":"ordinary:grant","record":{"sandbox_id":"sbx_erased"}},
            &context
        ));
        assert!(matches(
            diagnostic,
            &doc! {"_id":"diagnostic:grant","record":{"sandbox_id":"sbx_erased"}},
            &context
        ));
        assert!(matches(
            Erasure::Reference(Ref::Profiles),
            &doc! {"owner":"other","profile_id":"sbp_erased"},
            &context
        ));
        assert!(matches(
            Erasure::Reference(Ref::Identities),
            &doc! {},
            &context
        ));
        assert!(!matches(Erasure::Sealed, &doc! {}, &context));
    }

    #[test]
    fn destructive_selectors_require_scalar_authority() {
        let context = context();
        let activity = Erasure::Reference(Ref::ActivityTargets);
        assert!(!matches(
            activity,
            &doc! {"record":{"target":[
                {"kind":"subject","id":"other"},
                {"kind":"resource","id":"subject-erased"},
            ]}},
            &context,
        ));
        assert!(!matches(
            activity,
            &doc! {"record":{"target":{"kind":"subject","id":["subject-erased"]}}},
            &context,
        ));
        assert!(!matches(
            Erasure::Owner(&["record.actor"]),
            &doc! {"record":{"actor":["subject-erased","other"]}},
            &context,
        ));
        let linked = Erasure::Linked(Set::Sandboxes, &["sandbox_id"]);
        assert!(matches(linked, &doc! {"sandbox_id":"sbx_erased"}, &context));
        assert!(!matches(linked, &doc! {"sandbox_id":["sbx_erased"]}, &context));
        assert!(!matches(
            Erasure::Reference(Ref::DiagnosticBindings),
            &doc! {"_id":"diagnostic:grant","record":{
                "owner_subject":["subject-erased"],"sandbox_id":["sbx_erased"],
            }},
            &context,
        ));
        assert!(matches(
            Erasure::Reference(Ref::Shares),
            &doc! {"accepted_subjects":["other","subject-erased"]},
            &context,
        ));
    }

    #[test]
    fn selector_matches_late_identity_and_checks_the_full_key_prefix() {
        let mut context = context();
        context.sets.insert(
            Set::Sandboxes,
            ["first".to_owned(), "sbx_erased".to_owned()].into(),
        );
        let owner = Erasure::Owner(&["outer", "record.owner"]);
        assert!(matches(
            owner,
            &doc! {"outer":"other","record":{"owner":"subject-erased"}},
            &context
        ));
        assert!(!matches(
            owner,
            &doc! {"outer":"other","record":[{"owner":["also-other","subject-erased"]}]},
            &context
        ));
        let linked = Erasure::LinkedKey(Set::Sandboxes, "activity:");
        assert!(matches(
            linked,
            &doc! {"_id":"activity:sbx_erased:item"},
            &context
        ));
        assert!(!matches(
            linked,
            &doc! {"_id":"activity:sbx_erased-later:item"},
            &context
        ));
        assert!(!matches(
            linked,
            &doc! {"_id":["activity:sbx_erased:item"]},
            &context
        ));
        let visitor = Erasure::OwnerKey(KeyRule::VisitorDay);
        assert!(matches(
            visitor,
            &doc! {"_id":"+1:subject-erased"},
            &context
        ));
        assert!(!matches(visitor, &doc! {"_id":":subject-erased"}, &context));
        assert!(!matches(
            visitor,
            &doc! {"_id":"18446744073709551616:subject-erased"},
            &context
        ));
    }

    #[test]
    fn selector_request_limit_keys_keep_every_tier_in_order() {
        let context = context();
        let digest = layer2_core::document_artifacts::digest(b"subject:subject-erased");
        let expected = ["default", "create", "input"].map(|tier| format!("{tier}:{digest}"));
        assert_eq!(keys(&context, KeyRule::RequestLimit), expected);
        for key in expected {
            assert!(matches(
                Erasure::OwnerKey(KeyRule::RequestLimit),
                &doc! {"_id":key},
                &context
            ));
        }
    }

    #[test]
    fn serialized_selector_keeps_a_late_unreadable_or_matching_field() {
        let rule = Erasure::ProvenAbsentJson(&["first", "second"]);
        let context = context();
        assert!(!matches(rule, &doc! {"second":{"owner":"other"}}, &context));
        assert!(matches(
            rule,
            &doc! {"first":{"owner":"other"},"second":"{bad"},
            &context
        ));
        assert!(matches(
            rule,
            &doc! {"second":[{"link":"d1gest"}]},
            &context
        ));
        for stored in [
            doc! {"second":[{"nested":{"digest":"d1gest"}}, {"nested":{"digest":"other"}}]},
            doc! {"second":[{"nested":{"digest":"other"}}, {"nested":{"digest":"d1gest"}}]},
            doc! {"second":r#"[{"nested":{"digest":"d1gest"}},{"nested":{"digest":"other"}}]"#},
            doc! {"second":r#"[{"nested":{"digest":"other"}},{"nested":{"digest":"d1gest"}}]"#},
        ] {
            assert!(matches(rule, &stored, &context));
        }
        assert!(!matches(rule, &doc! {}, &context));
        assert!(!matches(rule, &doc! {"second":[]}, &context));
        assert!(!matches(rule, &doc! {"second":"[]"}, &context));
        assert!(matches(rule, &doc! {"second":null}, &context));
    }

    // #3296: identities inside a serialized record must block erasure.
    #[test]
    fn serialized_records_naming_the_subject_or_resources_fail_closed() {
        let rule = Erasure::ProvenAbsentJson(&["record"]);
        let context = context();
        let named = doc! {"_id": "a", "record": r#"{"intent":{"actor":"subject-erased"}}"#};
        let resource = doc! {"_id": "b", "record": r#"{"key":[{"sandbox":"sbx_erased"}]}"#};
        let unrelated = doc! {"_id": "c", "record": r#"{"actor":"someone-else","n":3}"#};
        let unreadable = doc! {"_id": "d", "record": "{not json"};
        let wrong_type = doc! {"_id": "e", "record": 7_i32};
        let absent = doc! {"_id": "activation", "share_id": "shr_x"};
        let share = doc! {"_id": "h", "record": r#"{"key":{"share_id":"shr_erased"}}"#};
        let digest = doc! {"_id": "i", "record": r#"{"basis":{"actor":"d1gest"}}"#};
        assert!(matches(rule, &digest, &context));
        let receipt = doc! {"_id": "grant_receipt:o", "share_id": "shr_erased"};
        assert!(matches(rule, &share, &context));
        assert!(matches(
            Erasure::ProvenAbsent(&["share_id"]),
            &receipt,
            &context
        ));
        assert!(!matches(
            Erasure::ProvenAbsent(&["share_id"]),
            &absent,
            &context
        ));
        let document = doc! {"_id": "f", "record": {"owner": "someone-else"}};
        let named_document = doc! {"_id": "g", "record": {"owner": ["subject-erased"]}};
        assert!(!matches(rule, &document, &context));
        assert!(matches(rule, &named_document, &context));
        assert!(matches(rule, &named, &context));
        assert!(matches(rule, &resource, &context));
        assert!(!matches(rule, &unrelated, &context));
        assert!(matches(rule, &unreadable, &context));
        assert!(matches(rule, &wrong_type, &context));
        assert!(!matches(rule, &absent, &context));
    }
}
