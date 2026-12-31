use cma_sandbox_domain::credential::{
    service_access_successor_allowed, InitialServiceConnection, RepositoryCredentialRequirement,
    SandboxCredentialAuthority, SandboxCredentialSource, SandboxCredentialState, SandboxRevokeDebt,
    SandboxServiceGrant,
    SandboxServiceScopeRevision, SandboxSignInState, ServiceConnectionSelection,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_types::{ServiceId, SubjectId};

fn retained_service_authority() -> SandboxCredentialState {
    let repo = ServiceId::new("repository");
    let owner = SubjectId("owner".into());
    let connection = ServiceConnectionSelection {
        service: repo.clone(),
        connection_id: "connection".into(),
    };
    SandboxCredentialState {
        source: SandboxCredentialSource::ManagedConnection {
            initial: InitialServiceConnection {
                selection: connection.clone(),
                requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
                repository: "owner/repository".into(),
            },
        },
        reaches: vec![repo.clone(), ServiceId::new("other")],
        service_grants: vec![SandboxServiceGrant {
            services: vec![ServiceId::new("one"), ServiceId::new("two")],
            authorized_by: owner.clone(),
            authorized_at: "recorded".into(),
            credential_generation_floor: 5,
        }],
        service_scope: Some(SandboxServiceScopeRevision {
            revision: 6,
            services: vec![repo.clone()],
            connection: Some(connection),
            authorized_by: owner,
            authorized_at: "recorded".into(),
            credential_generation_floor: 7,
            runtime: RuntimeBinding {
                runtime_id: "runtime".into(),
                runtime_version: "image".into(),
                boot_id: Some("boot".into()),
                provision_generation: Some(1),
                bound_at: "original binding".into(),
            },
            runtime_services: vec![repo],
        }),
        key_generation: 8,
        delivered: false,
        current: None,
        pending: None,
        revoke_debt: Vec::new(),
        sign_in: SandboxSignInState::NotRequired,
    }
}

#[test]
fn effective_service_reaches_preserve_scope_precedence_and_legacy_order() {
    let mut retained = retained_service_authority();
    let ids = |names: &[&str]| names.iter().map(|name| ServiceId::new(*name)).collect::<Vec<_>>();
    retained.reaches = ids(&["other", "one", "", "other"]);
    retained.service_grants[0].services = ids(&["two", "one", "é"]);
    let mut later = retained.service_grants[0].clone();
    later.services = ids(&["z", "two", "one-more"]);
    retained.service_grants.push(later);

    let scope = retained.service_scope.as_mut().unwrap();
    scope.services = ids(&["two", "one", "two"]);
    assert_eq!(retained.effective_reaches(), ids(&["two", "one", "two"]));

    retained.service_scope.as_mut().unwrap().services.clear();
    assert!(retained.effective_reaches().is_empty());

    retained.service_scope = None;
    assert_eq!(
        retained.effective_reaches(),
        ids(&["", "one", "one-more", "other", "two", "z", "é"]),
    );
    retained.reaches.clear();
    retained.service_grants.clear();
    assert!(retained.effective_reaches().is_empty());
}

#[test]
fn ordinary_save_preserves_ordered_service_authority() {
    let original = retained_service_authority();
    assert_eq!(original.service_access_generation_floor(), 7);
    let mut legacy = original.clone();
    legacy.service_scope = None;
    assert_eq!(legacy.service_access_generation_floor(), 5);
    let mut later_grant = legacy.service_grants[0].clone();
    later_grant.credential_generation_floor = 6;
    legacy.service_grants.push(later_grant);
    assert_eq!(legacy.service_access_generation_floor(), 6);
    let mut zero_scope = original.clone();
    zero_scope.service_scope.as_mut().unwrap().credential_generation_floor = 0;
    assert_eq!(zero_scope.service_access_generation_floor(), 0);
    legacy.service_grants.clear();
    assert_eq!(legacy.service_access_generation_floor(), 0);

    let mut next = original.clone();
    next.key_generation = 9;
    next.delivered = true;
    assert!(service_access_successor_allowed(&original, &next));
    let edits: [fn(&mut SandboxCredentialState); 8] = [
        |next| next.key_generation -= 1,
        |next| next.source = SandboxCredentialSource::Managed,
        |next| next.reaches.reverse(),
        |next| next.service_grants[0].services.reverse(),
        |next| next.service_grants[0].credential_generation_floor += 1,
        |next| next.service_scope = None,
        |next| next.service_scope.as_mut().unwrap().connection = None,
        |next| {
            next.service_scope
                .as_mut()
                .unwrap()
                .runtime
                .bound_at
                .push('x')
        },
    ];
    for edit in edits {
        let mut next = original.clone();
        edit(&mut next);
        assert!(!service_access_successor_allowed(&original, &next));
    }
}

#[test]
fn service_event_requires_the_recomputed_grant_and_exact_scope() {
    let before = retained_service_authority();
    let grant = &before.service_grants[0];
    // The transaction compares its optional recomputed result with the stored event.
    assert_eq!(Some(grant.clone()).as_ref(), Some(grant));
    assert_ne!(None, Some(grant));
    let grant_edits: [fn(&mut SandboxServiceGrant); 4] = [
        |value| value.services.reverse(),
        |value| value.authorized_by = SubjectId::new("other"),
        |value| value.authorized_at.push('x'),
        |value| value.credential_generation_floor += 1,
    ];
    for edit in grant_edits {
        let mut changed = grant.clone();
        edit(&mut changed);
        assert_ne!(Some(grant), Some(&changed));
    }
    let scope = before.service_scope.as_ref().unwrap();
    assert_eq!(scope.clone(), *scope);
    let edits: [fn(&mut SandboxServiceScopeRevision); 8] = [
        |value| value.revision += 1,
        |value| value.services.push(ServiceId::new("other")),
        |value| value.authorized_at.push('x'),
        |value| value.authorized_by = SubjectId::new("other"),
        |value| value.credential_generation_floor += 1,
        |value| value.connection.as_mut().unwrap().connection_id.push('x'),
        |value| value.runtime.boot_id = None,
        |value| value.runtime_services.clear(),
    ];
    for edit in edits {
        let mut changed = scope.clone();
        edit(&mut changed);
        assert_ne!(scope, &changed);
    }
}

#[test]
fn transaction_equality_includes_hydrated_lifecycle_fields() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::lifecycle::PendingFollowupUpdate;
    use cma_sandbox_domain::lifecycle_metadata::SandboxLifecycleMetadata;

    let before = SandboxLifecycleMetadata::<()>::default();
    let retained = serde_json::to_value(&before).unwrap();
    let edits: [fn(&mut SandboxLifecycleMetadata<()>); 6] = [
        |value| {
            value.pending_followup_update = Some(
                PendingFollowupUpdate::from_target(format!(
                    "example.test/runtime@sha256:{}",
                    "a".repeat(64)
                ))
                .unwrap(),
            );
        },
        |value| {
            value.op_lease = Some(
                ActiveOpLease::successor(
                    None,
                    "operation".into(),
                    MajorOpKind::ReviveSandbox,
                    "holder".into(),
                    10,
                )
                .unwrap(),
            );
        },
        |value| value.committed_revive_failure = Some((1, "failure")),
        |value| value.owner_slot_released = true,
        |value| value.rollback_image = Some("image".into()),
        |value| value.settled_rollback_update = true,
    ];
    for edit in edits {
        let mut changed = before.clone();
        edit(&mut changed);
        assert_ne!(before, changed);
        assert_eq!(serde_json::to_value(&changed).unwrap(), retained);
    }
}

#[test]
fn complete_credential_equality_detects_every_custody_field() {
    let mut original = retained_service_authority();
    let mut later_grant = original.service_grants[0].clone();
    later_grant.credential_generation_floor = 6;
    original.service_grants.push(later_grant);
    let receipt = SandboxCredentialAuthority {
        generation: 7,
        provider_key_id: "current-key".into(),
        provider_state_version: 2,
        issued_at: "issued".into(),
        expires_at: "expires".into(),
        grant_fingerprint: "grant".into(),
    };
    original.current = Some(receipt.clone());
    original.pending = Some(SandboxCredentialAuthority {
        generation: 8,
        provider_key_id: "pending-key".into(),
        ..receipt
    });
    original.revoke_debt = ["earlier-key", "later-key"]
        .map(|key| SandboxRevokeDebt {
            provider_key_id: key.into(),
            queued_at: "queued".into(),
        })
        .into();
    let unmodified = original.clone();
    assert_eq!(original, unmodified);
    let edits: [fn(&mut SandboxCredentialState); 22] = [
        |next| next.source = SandboxCredentialSource::Managed,
        |next| next.reaches.reverse(),
        |next| next.service_grants.clear(),
        |next| next.service_grants.reverse(),
        |next| next.service_scope = None,
        |next| next.service_scope.as_mut().unwrap().runtime.bound_at.push('x'),
        |next| next.key_generation += 1,
        |next| next.delivered = true,
        |next| next.current = None,
        |next| next.pending = None,
        |next| next.current.as_mut().unwrap().generation -= 1,
        |next| next.current.as_mut().unwrap().provider_key_id.push('x'),
        |next| next.current.as_mut().unwrap().provider_state_version += 1,
        |next| next.pending.as_mut().unwrap().issued_at.push('x'),
        |next| next.pending.as_mut().unwrap().expires_at.push('x'),
        |next| next.pending.as_mut().unwrap().grant_fingerprint.push('x'),
        |next| std::mem::swap(&mut next.current, &mut next.pending),
        |next| next.revoke_debt.clear(),
        |next| next.revoke_debt.reverse(),
        |next| next.revoke_debt[0].provider_key_id.push('x'),
        |next| next.revoke_debt[0].queued_at.push('x'),
        |next| next.sign_in = SandboxSignInState::Required,
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut changed = original.clone();
        edit(&mut changed);
        assert_ne!(original, changed, "mutation {index}");
        assert_ne!(changed, original, "mutation {index} in reverse");
    }
}

#[test]
fn credential_authority_requires_every_receipt_field() {
    use cma_sandbox_domain::sandbox::service_access::live_delivery_authority_matches;

    let original = SandboxCredentialAuthority {
        generation: 8,
        provider_key_id: "key".into(),
        provider_state_version: 2,
        issued_at: "issued".into(),
        expires_at: "expires".into(),
        grant_fingerprint: "grant".into(),
    };
    assert!(live_delivery_authority_matches(&original, &original.clone()));
    let edits: [fn(&mut SandboxCredentialAuthority); 6] = [
        |next| next.generation += 1,
        |next| next.provider_key_id.push('x'),
        |next| next.provider_state_version += 1,
        |next| next.issued_at.push('x'),
        |next| next.expires_at.push('x'),
        |next| next.grant_fingerprint.push('x'),
    ];
    for edit in edits {
        let mut changed = original.clone();
        edit(&mut changed);
        assert!(!live_delivery_authority_matches(&original, &changed));
    }
}

#[test]
fn revocation_debt_and_generation_boundaries() {
    use cma_sandbox_domain::credential::{append_revocation_debt, credential_generation_successor};

    assert_eq!(credential_generation_successor(0), Some(1));
    assert_eq!(credential_generation_successor(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(credential_generation_successor(u64::MAX), None);

    let mut debts = Vec::new();
    append_revocation_debt(&mut debts, "first".into(), "first-time".into());
    append_revocation_debt(&mut debts, "second".into(), "second-time".into());
    append_revocation_debt(&mut debts, "first".into(), "replayed-time".into());
    assert_eq!(debts.len(), 2);
    assert_eq!(debts[0].provider_key_id, "first");
    assert_eq!(debts[0].queued_at, "first-time");
    assert_eq!(debts[1].provider_key_id, "second");
    assert_eq!(debts[1].queued_at, "second-time");
}
