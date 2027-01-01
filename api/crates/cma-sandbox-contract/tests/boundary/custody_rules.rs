use cma_sandbox_contract::ingress_budget::custody_rules::{
    exact_custody_domain, exact_scope_transfer, required_custody, retained_custody_action, Attachments, Retention,
};

#[test]
fn ownership_guards_keep_root_and_attachment_independent() {
    assert!(required_custody(true, None));
    assert!(required_custody(true, Some(true)));
    assert!(!required_custody(false, None));
    assert!(!required_custody(true, Some(false)));
    assert!(!required_custody(false, Some(true)));
    assert!(exact_custody_domain(true, true));
    assert!(!exact_custody_domain(true, false));
    assert!(!exact_custody_domain(false, true));
}

#[test]
fn retention_copies_only_into_a_matching_root_with_no_target_attachment() {
    assert_eq!(retained_custody_action(true, Attachments::TargetMissing), Retention::Copy);
    assert_eq!(retained_custody_action(false, Attachments::TargetMissing), Retention::Refuse);
    assert_eq!(retained_custody_action(true, Attachments::SourceMissing), Retention::Keep);
    assert_eq!(retained_custody_action(true, Attachments::Both { same: true }), Retention::Keep);
    assert_eq!(retained_custody_action(true, Attachments::Both { same: false }), Retention::Refuse);
}

#[test]
fn scope_transfer_requires_an_exact_match() {
    assert!(exact_scope_transfer(Some(true)));
    assert!(!exact_scope_transfer(Some(false)));
    assert!(!exact_scope_transfer(None));
}
