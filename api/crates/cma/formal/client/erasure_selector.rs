use cma::store::account_erasure::selector_rules::{
    destructive_selector, receipt_author_matches, receipt_author_read, residue_rule_participates,
    Erasure, ReferenceRule,
};
use cma::store::account_erasure::selector_rules::{
    selector_activity_target, selector_field_identity_result, selector_join, selector_key_prefixes, selector_key_read, selector_names_overlap,
    selector_prefix_of, selector_read, selector_serialized_residue, JoinedSelector,
    SelectorIdentity, SelectorKeyRead, SelectorRead, SerializedSelectorField,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn both_absence_rules_participate_only_in_their_own_pass() {
    let json = Erasure::ProvenAbsentJson(&["record"]);
    let literal = Erasure::ProvenAbsent(&["owner"]);
    let destructive = Erasure::Owner(&["owner"]);
    let retained = Erasure::Reference(ReferenceRule::Documents);
    let json_unindexed = residue_rule_participates(json, false, false);
    let json_other_pass = residue_rule_participates(json, false, true);
    let literal_indexed = residue_rule_participates(literal, true, true);
    let literal_other_pass = residue_rule_participates(literal, true, false);
    let owner_indexed = residue_rule_participates(destructive, true, true);
    let reference = residue_rule_participates(retained, false, false);
    assert(json_unindexed && !json_other_pass && literal_indexed && !literal_other_pass && owner_indexed && !reference); // checks account_residue_rule_participation_rule with both_absence_rules_participate_only_in_their_own_pass in store::account_erasure::executor::residue::tests::owner_census_detects_a_match_only_in_serialized_absence
}

fn diagnostic_activity_and_documents_take_their_exact_paths() {
    let diagnostic = destructive_selector(Erasure::Reference(ReferenceRule::DiagnosticBindings));
    let activity = destructive_selector(Erasure::Reference(ReferenceRule::ActivityTargets));
    let documents = destructive_selector(Erasure::Reference(ReferenceRule::Documents));
    assert(diagnostic && activity && !documents); // checks erasure_selector_destructive_rule with diagnostic_activity_and_documents_take_their_exact_paths in store::account_erasure::selectors::json_residue_tests::catalog_distinguishes_destruction_from_reference_redaction
}

fn both_receipt_trees_read_only_comment_authors() {
    let plan = receipt_author_read();
    assert(plan.receipts@[0]@ == "record.receipts"@ && plan.receipts@[1]@ == "audit.receipts"@ && plan.author@ == "outcome.comment.author_subject"@); // checks erasure_receipt_author_read_rule with both_receipt_trees_read_only_comment_authors in store::account_erasure::selectors::json_residue_tests::a_comment_receipt_matches_the_exact_subject_in_either_tree
}

fn a_late_comment_author_matches_and_unrelated_comments_do_not() {
    let authors: &[&str] = &["other", "member"];
    assert(authors@.len() == 2);
    let member = receipt_author_matches(authors, "member");
    let stranger = receipt_author_matches(authors, "stranger");
    assert(exists |i: int| 0 <= i < authors@.len() && #[trigger] authors@[i]@ == "member"@) by {
        assert(authors@[1]@ == "member"@);
    }
    assert forall |i: int| 0 <= i < authors@.len() implies #[trigger] authors@[i]@ != "stranger"@ by {};
    assert(member && !stranger); // checks erasure_receipt_author_match_rule with a_late_comment_author_matches_and_unrelated_comments_do_not in store::account_erasure::selectors::json_residue_tests::a_comment_receipt_matches_the_exact_subject_in_either_tree
}


fn general_selector_preserves_the_activity_fields_and_skips_sealed_rows() {
    let activity = selector_read(Erasure::Reference(ReferenceRule::ActivityTargets));
    let diagnostic = selector_read(Erasure::Reference(ReferenceRule::DiagnosticBindings));
    let sealed = selector_read(Erasure::Sealed);
    let serialized = selector_read(Erasure::ProvenAbsentJson(&["record"]));
    let owner = selector_read(Erasure::Owner(&["record.actor"]));
    let references = selector_read(Erasure::Reference(ReferenceRule::Shares));
    let ghost digests = serialized matches SelectorRead::SerializedAbsence(fields, scope)
        && fields@ =~= seq!["record"] && scope@ =~= seq![
            Some(SelectorIdentity::Subject), Some(SelectorIdentity::Inventory),
            Some(SelectorIdentity::Shares), Some(SelectorIdentity::ExecutionDigests),
        ];
    let ghost subject_path = activity matches SelectorRead::Activity(path, kind, id, tag)
        && path@ == "record.target"@ && kind@ == "kind"@ && id@ == "id"@ && tag@ == "subject"@;
    let ghost diagnostic_keys = diagnostic matches SelectorRead::Diagnostic(prefix, owner, sandbox, set)
        && prefix@ == "diagnostic:"@ && owner@ == "record.owner_subject"@
        && sandbox@ == "record.sandbox_id"@ && set is Sandboxes;
    let ghost scalar_owner_and_reference = owner is ScalarSubject && references is SubjectReferences;
    assert(subject_path && diagnostic_keys && sealed is Skip && digests && scalar_owner_and_reference); // checks erasure_selector_read_rule with general_selector_preserves_the_activity_fields_and_skips_sealed_rows in store::account_erasure::selectors::json_residue_tests::reference_selector_reads_the_catalog_paths_and_requires_the_joined_verdict
}

fn activity_target_requires_one_complete_scalar_observation() {
    let owned = selector_activity_target(Some(("subject", "a")), "subject", "a");
    let other = selector_activity_target(Some(("subject", "b")), "subject", "a");
    let resource = selector_activity_target(Some(("resource", "a")), "subject", "a");
    let malformed = selector_activity_target(None, "subject", "a");
    assert(owned && !other && !resource && !malformed); // checks erasure_scalar_activity_target_rule with activity_target_requires_one_complete_scalar_observation in store::account_erasure::selectors::json_residue_tests::destructive_selectors_require_scalar_authority
}

fn general_selector_compares_the_last_observed_and_retained_identity() {
    let observed: &[&str] = &["other", "target"];
    let retained: &[&str] = &["earlier", "target"];
    assert(observed@.len() == 2 && retained@.len() == 2);
    assert(exists |i: int, j: int| 0 <= i < observed@.len() && 0 <= j < retained@.len()
        && (#[trigger] observed@[i])@ == (#[trigger] retained@[j])@) by {
        assert(observed@[1]@ == retained@[1]@);
    }
    let found = selector_names_overlap(observed, retained);
    assert(found); // checks erasure_selector_overlap_rule with general_selector_compares_the_last_observed_and_retained_identity in store::account_erasure::selectors::json_residue_tests::selector_matches_late_identity_and_checks_the_full_key_prefix
}

fn general_selector_checks_the_last_complete_prefix(short: &str, accepted: &str, key: &str)
    requires short.spec_bytes() =~= seq![122u8],
        accepted.spec_bytes() =~= seq![107u8, 58u8],
        key.spec_bytes() =~= seq![107u8, 58u8, 120u8],
{
    let prefixes: &[&str] = &[short, accepted];
    assert(prefixes@.len() == 2);
    assert(prefixes@[1].spec_bytes() =~= seq![107u8, 58u8]);
    assert(key.spec_bytes() =~= seq![107u8, 58u8, 120u8]);
    assert(selector_prefix_of(prefixes@[1].spec_bytes(), key.spec_bytes())) by {
        assert forall |i: int| 0 <= i < prefixes@[1].spec_bytes().len()
            implies #[trigger] prefixes@[1].spec_bytes()[i] == key.spec_bytes()[i] by {
            assert(i == 0 || i == 1);
        }
    }
    assert(exists |i: int| 0 <= i < prefixes@.len()
        && selector_prefix_of(#[trigger] prefixes@[i].spec_bytes(), key.spec_bytes())) by {
        assert(selector_prefix_of(prefixes@[1].spec_bytes(), key.spec_bytes()));
    }
    let present = selector_key_prefixes(Some(key), prefixes);
    let absent = selector_key_prefixes(None, prefixes);
    assert(present && !absent); // checks erasure_selector_prefix_rule with general_selector_checks_the_last_complete_prefix in store::account_erasure::selectors::json_residue_tests::selector_matches_late_identity_and_checks_the_full_key_prefix
}

fn general_selector_diagnostic_requires_its_key_even_with_an_owned_sandbox() {
    let linked = selector_join(JoinedSelector::Diagnostic { typed_key: true, owner: false, sandbox: true });
    let foreign_key = selector_join(JoinedSelector::Diagnostic { typed_key: false, owner: false, sandbox: true });
    let comment = selector_join(JoinedSelector::Document { named: false, comment_receipt: true });
    assert(linked && !foreign_key && comment); // checks erasure_selector_join_rule with general_selector_diagnostic_requires_its_key_even_with_an_owned_sandbox in store::account_erasure::selectors::json_residue_tests::reference_selector_reads_the_catalog_paths_and_requires_the_joined_verdict
}

fn general_selector_preserves_a_late_unreadable_serialized_field() {
    let identities: &[&str] = &["other", "digest"];
    let fields: &[SerializedSelectorField] = &[
        SerializedSelectorField::Missing,
        SerializedSelectorField::Decoded(vec![]),
        SerializedSelectorField::Unreadable,
    ];
    let first: &[SerializedSelectorField] = &[
        SerializedSelectorField::Decoded(vec!["digest", "unrelated"]),
    ];
    let last: &[SerializedSelectorField] = &[
        SerializedSelectorField::Decoded(vec!["unrelated", "digest"]),
    ];
    assert(fields@.len() == 3);
    assert(exists |i: int| 0 <= i < fields@.len() && selector_field_identity_result(#[trigger] fields@[i], identities@, true)) by {
        assert(selector_field_identity_result(fields@[2], identities@, true));
    }
    assert(exists |i: int| 0 <= i < first@.len() && selector_field_identity_result(#[trigger] first@[i], identities@, true)) by {
        let strings = match first@[0] {
            SerializedSelectorField::Decoded(strings) => strings,
            _ => arbitrary(),
        };
        assert(cma::store::account_erasure::selector_rules::erasure_selector_overlap_rule(strings@, identities@, true)) by {
            assert(strings@[0]@ == identities@[1]@);
        }
        assert(selector_field_identity_result(first@[0], identities@, true));
    }
    assert(exists |i: int| 0 <= i < last@.len() && selector_field_identity_result(#[trigger] last@[i], identities@, true)) by {
        let strings = match last@[0] {
            SerializedSelectorField::Decoded(strings) => strings,
            _ => arbitrary(),
        };
        assert(cma::store::account_erasure::selector_rules::erasure_selector_overlap_rule(strings@, identities@, true)) by {
            assert(strings@[1]@ == identities@[1]@);
        }
        assert(selector_field_identity_result(last@[0], identities@, true));
    }
    let found = selector_serialized_residue(fields, identities);
    let first_found = selector_serialized_residue(first, identities);
    let last_found = selector_serialized_residue(last, identities);
    let clear = selector_serialized_residue(&[], identities);
    assert(found && first_found && last_found && !clear); // checks erasure_selector_serialized_rule with general_selector_preserves_a_late_unreadable_serialized_field in store::account_erasure::selectors::json_residue_tests::serialized_selector_keeps_a_late_unreadable_or_matching_field
}


fn request_limit_selector_keeps_every_tier_and_subject_prefix() {
    let read = selector_key_read(cma::store::account_erasure::selector_rules::KeyRule::RequestLimit);
    let ghost request_limit = read matches SelectorKeyRead::RequestLimit { subject_prefix, tiers }
        && subject_prefix@ == "subject:"@ && tiers@ =~= seq!["default", "create", "input"];
    assert(request_limit); // checks erasure_selector_key_read_rule with request_limit_selector_keeps_every_tier_and_subject_prefix in store::account_erasure::selectors::json_residue_tests::selector_request_limit_keys_keep_every_tier_in_order
}

}
