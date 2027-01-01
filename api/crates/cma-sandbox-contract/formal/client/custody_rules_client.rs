use cma_sandbox_contract::ingress_budget::custody_rules::{
    attach_result_scope, exact_custody_domain, exact_scope_transfer, inherit_scope, required_custody,
    retained_custody_action, scope_for_sharing, Attachments, Retention,
};
use vstd::prelude::*;

verus! {

pub fn check_required_custody() {
    let unrestricted = required_custody(true, None);
    assert(unrestricted); // checks required_custody_rule with custody_rules_client::check_required_custody in custody_rules::ownership_guards_keep_root_and_attachment_independent
    let foreign_attachment = required_custody(true, Some(false));
    assert(!foreign_attachment);
    let foreign_root = required_custody(false, Some(true));
    assert(!foreign_root);
}

pub fn check_exact_custody_domain() {
    let same = exact_custody_domain(true, true);
    assert(same); // checks exact_custody_domain_rule with custody_rules_client::check_exact_custody_domain in custody_rules::ownership_guards_keep_root_and_attachment_independent
    let foreign_attachment = exact_custody_domain(true, false);
    assert(!foreign_attachment);
    let foreign_root = exact_custody_domain(false, true);
    assert(!foreign_root);
}

pub fn check_retained_custody_action() {
    let copy = retained_custody_action(true, Attachments::TargetMissing);
    assert(copy == Retention::Copy); // checks retained_custody_action_rule with custody_rules_client::check_retained_custody_action in custody_rules::retention_copies_only_into_a_matching_root_with_no_target_attachment
    let foreign = retained_custody_action(false, Attachments::TargetMissing);
    assert(foreign == Retention::Refuse);
    let incompatible = retained_custody_action(true, Attachments::Both { same: false });
    assert(incompatible == Retention::Refuse);
    let retained = retained_custody_action(true, Attachments::SourceMissing);
    assert(retained == Retention::Keep);
}

pub fn check_exact_scope_transfer() {
    let same = exact_scope_transfer(Some(true));
    assert(same); // checks exact_scope_transfer_rule with custody_rules_client::check_exact_scope_transfer in custody_rules::scope_transfer_requires_an_exact_match
    let mismatched = exact_scope_transfer(None);
    assert(!mismatched);
    let foreign = exact_scope_transfer(Some(false));
    assert(!foreign);
}

pub fn check_scope_for_sharing() {
    let unowned = scope_for_sharing(None::<u8>);
    assert(unowned matches Err(phase) && phase@ == "unowned result sharing"@); // checks scope_for_sharing_rule with custody_rules_client::check_scope_for_sharing in custody_rules::sharing_requires_the_original_result_scope
    let original = scope_for_sharing(Some(41u8));
    assert(original == Ok(41u8));
}

pub fn check_attach_result_scope() {
    let failure = attach_result_scope(Err::<u16, u8>(17u8), Some(41u8));
    assert(failure == Err((17u8, Some(41u8)))); // checks attach_result_scope_rule with custody_rules_client::check_attach_result_scope in custody_rules::transpose_retains_scope_for_success_and_error
    let success = attach_result_scope(Ok::<u16, u8>(29u16), Some(53u8));
    assert(success == Ok((29u16, Some(53u8))));
    let unowned = attach_result_scope(Err::<u16, u8>(23u8), None::<u8>);
    assert(unowned == Err((23u8, None)));
}

pub fn check_inherit_scope() {
    let inherited = inherit_scope(Some(41u8), 17u16);
    assert(inherited == Ok((41u8, 17u16))); // checks inherit_scope_rule with custody_rules_client::check_inherit_scope in custody_rules::transpose_retains_scope_for_success_and_error
    let unowned = inherit_scope(None::<u8>, 23u16);
    assert(unowned == Err(23u16));
}

}
