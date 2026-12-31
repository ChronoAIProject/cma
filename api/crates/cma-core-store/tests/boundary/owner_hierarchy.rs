use cma_core_store::owner_hierarchy::rules::*;

#[test]
fn hierarchy_rules_keep_the_policy_and_archive_checks() {
    for (first, refusal) in [
        (None, None),
        (Some(PolicyOwner::Person), None),
        (Some(PolicyOwner::Malformed), Some(PolicyRefusal::Malformed)),
        (
            Some(PolicyOwner::Unreadable),
            Some(PolicyRefusal::Unreadable),
        ),
        (
            Some(PolicyOwner::Organization),
            Some(PolicyRefusal::Organization),
        ),
    ] {
        assert_eq!(inventory_policy_refusal(1, first), refusal);
        for policies in [2, 3, usize::MAX] {
            assert_eq!(
                inventory_policy_refusal(policies, first),
                Some(PolicyRefusal::Duplicate)
            );
        }
    }
    assert_eq!(inventory_policy_refusal(0, None), None);
    for (status, skips_retired, after) in [
        (None, false, None),
        (Some("paused"), true, Some("sbx_after")),
        (None, true, Some("")),
    ] {
        assert_eq!(
            page_conditions(status, skips_retired, after),
            PageConditions {
                status,
                skips_retired,
                after
            }
        );
    }

    let completed = ArchiveIdentity {
        object_reference: "object",
        sha256: "digest",
    };
    assert!(archive_is_the_completed_snapshot(completed, completed));
    for other in ["", "Object", "digest", "object "] {
        assert!(!archive_is_the_completed_snapshot(
            completed,
            ArchiveIdentity {
                object_reference: other,
                ..completed
            }
        ));
    }
    for other in ["", "Digest", "object"] {
        assert!(!archive_is_the_completed_snapshot(
            completed,
            ArchiveIdentity {
                sha256: other,
                ..completed
            }
        ));
    }
}

#[test]
fn an_owner_page_row_reports_its_first_policy_defect() {
    use cma_core_store::owner_hierarchy::validate_inventory_policy;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::{doc, Bson, Document};

    let sandbox = super::retained_decisions::sandbox();
    let check = |row: Document, personal: Result<bool, SandboxStoreError>| {
        let reader = |_: &Document, _: &layer2_core::sandbox::Sandbox| personal.clone();
        match validate_inventory_policy(&row, &sandbox, reader) {
            Ok(()) => String::new(),
            Err(SandboxStoreError::Corrupt(reason)) => reason,
            Err(other) => panic!("unexpected refusal {other:?}"),
        }
    };
    let unreadable = || Err(SandboxStoreError::Conflict);
    assert_eq!(check(doc! {}, Ok(true)), "missing inventory policy lookup");
    assert_eq!(
        check(doc! { "inventory_policy": Bson::Null }, Ok(true)),
        "missing inventory policy lookup"
    );
    assert_eq!(check(doc! { "inventory_policy": [] }, unreadable()), "");
    assert_eq!(check(doc! { "inventory_policy": [{}] }, Ok(true)), "");
    assert_eq!(
        check(doc! { "inventory_policy": [{}] }, Ok(false)),
        "personal inventory selected an organization"
    );
    assert_eq!(
        check(doc! { "inventory_policy": [{}] }, unreadable()),
        "invalid inventory ownership policy"
    );
    assert_eq!(
        check(doc! { "inventory_policy": [1] }, Ok(true)),
        "invalid inventory policy"
    );
    assert_eq!(
        check(doc! { "inventory_policy": [1, {}] }, unreadable()),
        "duplicate inventory policy"
    );
}
