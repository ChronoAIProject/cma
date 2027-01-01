use cma::store::account_erasure::selector_rules::{
    destructive_selector, receipt_author_matches, receipt_author_read, Erasure, ReferenceRule,
};
use vstd::prelude::*;

verus! {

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

}
