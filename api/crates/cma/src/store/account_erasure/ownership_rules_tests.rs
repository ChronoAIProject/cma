use super::ownership_rules::{owner_protection, root_protection, row_protection};
use super::ownership_rules::{RootProtection, RowProtection};

#[test]
fn an_organization_target_protects_without_a_lineage_read() {
    assert!(matches!(row_protection(true, None), RowProtection::Protect));
    assert!(matches!(
        row_protection(false, None),
        RowProtection::ReadLineage
    ));
    assert!(matches!(
        row_protection(false, Some(&[false, false, true])),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(false, Some(&[true, false])),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(false, Some(&[false, false])),
        RowProtection::Unprotected
    ));
    assert!(matches!(
        row_protection(false, Some(&[])),
        RowProtection::Unprotected
    ));
}

#[test]
fn a_second_foreign_owner_protects_the_live_row() {
    assert!(owner_protection("member", &["member", "other"], false));
    assert!(!owner_protection("member", &["member", "member"], true));
    assert!(owner_protection("member", &[], true));
    assert!(!owner_protection("member", &[], false));
}

#[test]
fn a_root_distinguishes_organization_foreign_and_missing_owner() {
    assert!(matches!(
        root_protection("member", Some("organization"), Some("other")),
        RootProtection::Organization
    ));
    assert!(matches!(
        root_protection("member", None, Some("other")),
        RootProtection::Foreign
    ));
    assert!(matches!(
        root_protection("member", None, None),
        RootProtection::Unprotected
    ));
}
