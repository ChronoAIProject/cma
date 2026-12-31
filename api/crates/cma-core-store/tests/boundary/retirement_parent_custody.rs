use cma_core_store::sandbox_storage::retirement_parent_custody::rules::{
    credential_custody, parent_custody, settled_credential, ChangedCustody, CredentialCustody,
};

#[test]
fn settlement_clears_authority_delivery_and_debt_only() {
    let settled = settled_credential(CredentialCustody {
        retained: ("managed", 4),
        delivered: true,
        current: Some("current-key"),
        pending: Some("pending-key"),
        revoke_debt: vec!["old-key", "older-key"],
    });
    assert_eq!(
        settled,
        CredentialCustody {
            retained: ("managed", 4),
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
        }
    );
}

#[test]
fn only_the_unchanged_or_settled_credential_passes() {
    let settle = |_: &&'static str| "settled";
    let equal = |left: &&'static str, right: &&'static str| left == right;
    assert!(credential_custody(&"original", &"original", settle, equal));
    assert!(credential_custody(&"original", &"settled", settle, equal));
    assert!(!credential_custody(&"original", &"new-key", settle, equal));
}

#[test]
fn an_admitted_action_pins_both_parents_lifecycle_and_credential() {
    #[derive(Clone, Copy)]
    struct Parent(&'static str, u64, &'static str);
    let guard = |action: Option<&&'static str>, next: Parent| {
        parent_custody(
            action,
            &Parent("runtime-a", 1, "key-a"),
            &next,
            |action: &&'static str, parent: &Parent| *action == parent.0,
            |left: &Parent, right: &Parent| left.1 == right.1,
            |left: &Parent, right: &Parent| left.2 == right.2,
        )
    };
    let unchanged = Parent("runtime-a", 1, "key-a");
    assert_eq!(guard(Some(&"runtime-a"), unchanged), Ok(()));
    assert_eq!(guard(None, Parent("runtime-b", 2, "key-b")), Ok(()));
    for (action, next) in [
        ("runtime-b", Parent("runtime-b", 1, "key-a")),
        ("runtime-a", Parent("runtime-b", 1, "key-a")),
        ("runtime-a", Parent("runtime-a", 2, "key-a")),
        ("runtime-a", Parent("runtime-a", 1, "key-b")),
    ] {
        assert_eq!(guard(Some(&action), next), Err(ChangedCustody));
    }
}
