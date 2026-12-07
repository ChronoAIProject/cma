use cmaeg_github::*;
use serde_json::json;

fn active_scope() -> BindingScope {
    BindingScope {
        app_id: 42,
        account_id: 123,
        status: "active".into(),
        authority_revision: 1,
        version: 2,
        repository_ids: vec![1001, 1002],
        requested_repository_ids: vec![1001, 1002],
        approved_repository_ids: vec![1001, 1002],
        excluded_repository_ids: Vec::new(),
    }
}

#[test]
fn exclude_repository_records_only_scoped_repositories_and_keeps_exclusions_sorted() {
    let mut scope = active_scope();
    exclude_repository(&mut scope, 9999);
    assert_eq!(scope.repository_ids, vec![1001, 1002]);
    assert!(scope.excluded_repository_ids.is_empty());

    exclude_repository(&mut scope, 1002);
    exclude_repository(&mut scope, 1001);
    exclude_repository(&mut scope, 1002);
    assert!(scope.repository_ids.is_empty());
    assert_eq!(scope.excluded_repository_ids, vec![1001, 1002]);
}

#[test]
fn is_repository_approved_requires_active_non_excluded_membership() {
    let mut scope = active_scope();
    assert!(is_repository_approved(&scope, 1001));
    assert!(!is_repository_approved(&scope, 9999));

    scope.excluded_repository_ids.push(1001);
    assert!(!is_repository_approved(&scope, 1001));

    scope.excluded_repository_ids.clear();
    scope.status = "suspended".into();
    assert!(!is_repository_approved(&scope, 1001));
}

#[test]
fn repository_lifecycle_enforces_installation_presence_and_tightening() {
    let scope = active_scope();
    // installation absent is invalid
    let missing_install = json!({
        "action": "deleted",
        "repository": {"id": 1001, "owner": {"id": 123}}
    });
    assert_eq!(
        apply_lifecycle_event(&scope, "repository", &missing_install),
        Err(AuthorityError::Invalid)
    );

    // installation present without app_id is permitted; mismatched u64 app_id is rejected
    let no_app_id = json!({
        "action": "renamed",
        "installation": {"id": 99},
        "repository": {"id": 1001, "owner": {"id": 123}}
    });
    let transition = apply_lifecycle_event(&scope, "repository", &no_app_id).unwrap();
    assert!(!transition.authority_changed);
    assert_eq!(transition.repository_id, Some(1001));
    assert_eq!(transition.action, "renamed");
    assert_eq!(transition.scope.version, scope.version);
    assert_eq!(
        transition.scope.authority_revision,
        scope.authority_revision
    );

    let wrong_app_id = json!({
        "action": "renamed",
        "installation": {"id": 99, "app_id": 777},
        "repository": {"id": 1001, "owner": {"id": 123}}
    });
    assert_eq!(
        apply_lifecycle_event(&scope, "repository", &wrong_app_id),
        Err(AuthorityError::Invalid)
    );

    // deleted repository in scope tightens version and authority_revision
    let deleted = json!({
        "action": "deleted",
        "installation": {"id": 99, "app_id": 42},
        "repository": {"id": 1001, "owner": {"id": 123}}
    });
    let transition = apply_lifecycle_event(&scope, "repository", &deleted).unwrap();
    assert!(transition.authority_changed);
    assert_eq!(transition.scope.version, 3);
    assert_eq!(transition.scope.authority_revision, 2);
    assert_eq!(transition.scope.repository_ids, vec![1002]);
    assert_eq!(transition.scope.excluded_repository_ids, vec![1001]);

    // outside-scope transfer still bumps version but not authority_revision
    let outside_transfer = json!({
        "action": "transferred",
        "installation": {"id": 99},
        "repository": {"id": 5555, "owner": {"id": 123}}
    });
    let transition = apply_lifecycle_event(&scope, "repository", &outside_transfer).unwrap();
    assert!(transition.authority_changed);
    assert_eq!(transition.scope.version, 3);
    assert_eq!(transition.scope.authority_revision, 1);
    assert!(transition.scope.excluded_repository_ids.is_empty());

    // mismatched owner triggers tightening even on renamed action
    let owner_mismatch = json!({
        "action": "renamed",
        "installation": {"id": 99},
        "repository": {"id": 1002, "owner": {"id": 999}}
    });
    let transition = apply_lifecycle_event(&scope, "repository", &owner_mismatch).unwrap();
    assert!(transition.authority_changed);
    assert_eq!(transition.scope.version, 3);
    assert_eq!(transition.scope.authority_revision, 2);
    assert_eq!(transition.scope.repository_ids, vec![1001]);
    assert_eq!(transition.scope.excluded_repository_ids, vec![1002]);
}

#[test]
fn installation_repositories_removed_bumps_version_even_outside_scope() {
    let scope = active_scope();
    let removed_outside = json!({
        "action": "removed",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}},
        "repositories_added": [],
        "repositories_removed": [{"id": 8888}]
    });
    let transition =
        apply_lifecycle_event(&scope, "installation_repositories", &removed_outside).unwrap();
    assert!(transition.authority_changed);
    assert_eq!(transition.repository_id, None);
    assert_eq!(transition.scope.version, 3);
    assert_eq!(transition.scope.authority_revision, 1);
    assert_eq!(transition.scope.repository_ids, vec![1001, 1002]);
    assert!(transition.scope.excluded_repository_ids.is_empty());

    let removed_empty = json!({
        "action": "removed",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}},
        "repositories_added": [],
        "repositories_removed": []
    });
    let transition =
        apply_lifecycle_event(&scope, "installation_repositories", &removed_empty).unwrap();
    assert!(!transition.authority_changed);
    assert_eq!(transition.scope.version, 2);

    let added = json!({
        "action": "added",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}},
        "repositories_added": [{"id": 2001}],
        "repositories_removed": []
    });
    let transition = apply_lifecycle_event(&scope, "installation_repositories", &added).unwrap();
    assert!(!transition.authority_changed);
    assert_eq!(transition.scope.repository_ids, vec![1001, 1002]);

    let zero_id = json!({
        "action": "removed",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}},
        "repositories_added": [],
        "repositories_removed": [{"id": 0}]
    });
    assert_eq!(
        apply_lifecycle_event(&scope, "installation_repositories", &zero_id),
        Err(AuthorityError::Invalid)
    );
}

#[test]
fn installation_lifecycle_tightens_status_never_widens_and_handles_overflow() {
    let scope = active_scope();
    let suspend = json!({
        "action": "suspend",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}}
    });
    let suspended = apply_lifecycle_event(&scope, "installation", &suspend).unwrap();
    assert!(suspended.authority_changed);
    assert_eq!(suspended.scope.status, "suspended");
    assert_eq!(suspended.scope.version, 3);
    assert_eq!(suspended.scope.authority_revision, 2);

    let unsuspend = json!({
        "action": "unsuspend",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}}
    });
    let unchanged = apply_lifecycle_event(&suspended.scope, "installation", &unsuspend).unwrap();
    assert!(!unchanged.authority_changed);
    assert_eq!(unchanged.scope.status, "suspended");

    let deleted = json!({
        "action": "deleted",
        "installation": {"id": 99, "app_id": 42, "account": {"id": 123}}
    });
    let uninstalled = apply_lifecycle_event(&suspended.scope, "installation", &deleted).unwrap();
    assert!(uninstalled.authority_changed);
    assert_eq!(uninstalled.scope.status, "uninstalled");

    // suspend cannot downgrade uninstalled back to suspended
    let after_uninstall =
        apply_lifecycle_event(&uninstalled.scope, "installation", &suspend).unwrap();
    assert!(!after_uninstall.authority_changed);
    assert_eq!(after_uninstall.scope.status, "uninstalled");

    // unknown event is Invalid
    assert_eq!(
        apply_lifecycle_event(&scope, "push", &suspend),
        Err(AuthorityError::Invalid)
    );

    // checked_add overflow is Unavailable, never Invalid
    let mut rev_max = active_scope();
    rev_max.authority_revision = u64::MAX;
    assert_eq!(
        apply_lifecycle_event(&rev_max, "installation", &suspend),
        Err(AuthorityError::Unavailable)
    );
    let mut ver_max = active_scope();
    ver_max.version = u64::MAX;
    assert_eq!(
        apply_lifecycle_event(&ver_max, "installation", &suspend),
        Err(AuthorityError::Unavailable)
    );
}

#[test]
fn binding_verification_updates_scope_and_enforces_uninstalled_and_overflow() {
    let mut pending = BindingScope {
        status: "pending_verification".into(),
        authority_revision: 0,
        version: 1,
        repository_ids: Vec::new(),
        requested_repository_ids: vec![1001, 1002],
        approved_repository_ids: Vec::new(),
        excluded_repository_ids: vec![1001, 1002, 9999],
        ..active_scope()
    };
    let active = apply_binding_verification(&pending, &[1002]).unwrap();
    assert_eq!(active.status, "active");
    assert_eq!(active.version, 2);
    assert_eq!(active.authority_revision, 1);
    assert_eq!(active.repository_ids, vec![1002]);
    assert_eq!(active.approved_repository_ids, vec![1002]);
    assert_eq!(active.excluded_repository_ids, vec![1001]);

    // re-approving the exact same set in a different order does not bump authority_revision
    let two = apply_binding_verification(&active, &[1002, 1001]).unwrap();
    assert_eq!(two.authority_revision, 2);
    let reordered = apply_binding_verification(&two, &[1001, 1002]).unwrap();
    assert_eq!(reordered.version, two.version + 1);
    assert_eq!(reordered.authority_revision, two.authority_revision);
    assert_eq!(reordered.repository_ids, vec![1001, 1002]);

    pending.status = "uninstalled".into();
    assert_eq!(
        apply_binding_verification(&pending, &[1001]),
        Err(AuthorityError::Forbidden)
    );

    let mut overflow = active_scope();
    overflow.version = u64::MAX;
    assert_eq!(
        apply_binding_verification(&overflow, &[1001, 1002]),
        Err(AuthorityError::Unavailable)
    );
    overflow.version = 2;
    overflow.authority_revision = u64::MAX;
    assert_eq!(
        apply_binding_verification(&overflow, &[1001]),
        Err(AuthorityError::Unavailable)
    );
}

#[test]
fn classify_delivery_authority_preserves_owner_change_order_and_unavailable_semantics() {
    let scope = active_scope();
    assert_eq!(
        classify_delivery_authority(&scope, 1001, 123),
        Ok(DeliveryAuthorityDecision::Approved)
    );
    assert_eq!(
        classify_delivery_authority(&scope, 9999, 123),
        Ok(DeliveryAuthorityDecision::Ignored {
            reason: "repository_not_approved",
            authority_revision: 1,
        })
    );

    // Owner change on an active eligible repository excludes it and bumps both version and revision
    let decision = classify_delivery_authority(&scope, 1001, 555).unwrap();
    match decision {
        DeliveryAuthorityDecision::OwnerChanged {
            scope: updated,
            previous_version,
            reason,
        } => {
            assert_eq!(previous_version, 2);
            assert_eq!(reason, "repository_owner_changed");
            assert_eq!(updated.version, 3);
            assert_eq!(updated.authority_revision, 2);
            assert_eq!(updated.repository_ids, vec![1002]);
            assert_eq!(updated.excluded_repository_ids, vec![1001]);
        }
        other => panic!("unexpected decision: {other:?}"),
    }

    // Owner change on an ineligible repository still bumps version, not authority_revision
    let decision = classify_delivery_authority(&scope, 9999, 555).unwrap();
    match decision {
        DeliveryAuthorityDecision::OwnerChanged {
            scope: updated,
            previous_version,
            reason,
        } => {
            assert_eq!(previous_version, 2);
            assert_eq!(reason, "repository_owner_changed");
            assert_eq!(updated.version, 3);
            assert_eq!(updated.authority_revision, 1);
            assert!(updated.excluded_repository_ids.is_empty());
        }
        other => panic!("unexpected decision: {other:?}"),
    }

    // Non-active status mapping and unknown status -> Unavailable (503), not Invalid (400)
    for (status, expected_reason) in [
        ("pending_verification", "installation_pending_verification"),
        ("suspended", "installation_suspended"),
        ("uninstalled", "installation_uninstalled"),
    ] {
        let mut s = active_scope();
        s.status = status.into();
        assert_eq!(
            classify_delivery_authority(&s, 1001, 123),
            Ok(DeliveryAuthorityDecision::Ignored {
                reason: expected_reason,
                authority_revision: 1,
            })
        );
    }

    let mut unknown = active_scope();
    unknown.status = "corrupted_state".into();
    assert_eq!(
        classify_delivery_authority(&unknown, 1001, 123),
        Err(AuthorityError::Unavailable)
    );

    let mut ver_max = active_scope();
    ver_max.version = u64::MAX;
    assert_eq!(
        classify_delivery_authority(&ver_max, 1001, 555),
        Err(AuthorityError::Unavailable)
    );

    let mut rev_max = active_scope();
    rev_max.authority_revision = u64::MAX;
    assert_eq!(
        classify_delivery_authority(&rev_max, 1001, 555),
        Err(AuthorityError::Unavailable)
    );
}
