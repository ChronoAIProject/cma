use bson::doc;
use cma_access::{
    execution_erasure::{
        attribution_document, erasure_barrier_matches, erasure_barrier_updated, erasure_effect,
        erasure_effects_complete, erasure_effects_deleted, erasure_family_count_matches,
        erasure_family_scan, erasure_ids_deleted, erasure_member_generation,
        erasure_member_removable, erasure_operation_has_origin, erasure_operation_observed,
        erasure_operation_removable, matches_erasure_actor, member_erasure, owns_erasure_sandbox,
        same_erasure_scope, ErasureEffect, ErasureEffectIdentity, ErasureMemberGeneration,
        ErasureMemberIdentity, MemberErasure, RetainedErasureKeys,
    },
    revocations::ExecutionError,
};
use cma_runtime_wire::resource_execution_protocol::{
    BarrierRequestV1, Digest, EffectOutcome, ExecutionBasisV1, ExecutionKey, Generation,
    GrantFamilyKey, MemberKey, OpaqueId, ProtectedCapability, ProtocolError, ReceiverKey,
    ReceiverKind, ReleaseKey, RevocationKeyV1, StopReason, PROTOCOL_VERSION,
};
use cma_types::{
    resource_access::{ResourceActor, ResourceOwner, ResourceTarget},
    AgentId, LaunchId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};

#[test]
fn attribution_preserves_identity_and_optional_fields() {
    let owner = ResourceOwner::Person {
        subject: SubjectId("owner_a".into()),
    };
    let organization = ResourceOwner::Organization {
        subject: SubjectId("org_a".into()),
    };
    let actor = SubjectId("actor_b".into());
    let share = OpaqueId::new("share_a").unwrap();
    assert_eq!(
        attribution_document("sbx_a", &owner, Some(&actor), Some(&share)),
        Ok(doc! {
            "sandbox_id":"sbx_a",
            "owner_subject":"owner_a",
            "actor_subject":"actor_b",
            "share_id":"share_a",
        })
    );
    assert_eq!(
        attribution_document("sbx_a", &organization, None, Some(&share)),
        Ok(doc! {"sandbox_id":"sbx_a","share_id":"share_a"})
    );
    assert_eq!(
        attribution_document("sbx_a", &owner, None, None),
        Ok(doc! {"sandbox_id":"sbx_a","owner_subject":"owner_a"})
    );
    let invalid = ExecutionError::Protocol(ProtocolError::InvalidIdentity);
    assert_eq!(
        attribution_document(" ", &owner, Some(&actor), Some(&share)),
        Err(invalid.clone())
    );
    assert_eq!(
        attribution_document("sbx_a", &organization, Some(&SubjectId(" ".into())), None),
        Err(invalid)
    );
}

#[test]
fn retained_grant_rows_require_their_share_and_origin() {
    use cma_access::execution_erasure::{
        check_retained_grant_origin, retained_grant_keys, retained_grant_pair,
    };

    let family = GrantFamilyKey {
        origin: Digest::new(&"a".repeat(64)).unwrap(),
        share_id: OpaqueId::new("share").unwrap(),
        generation: Generation::new(1).unwrap(),
    };
    let keys = RetainedErasureKeys {
        sandbox_id: "sandbox",
        owner_subject: Some("owner"),
        actor_subject: None,
        share_id: Some("share"),
    };
    assert_eq!(retained_grant_keys(None, &family), Ok(()));
    assert_eq!(
        retained_grant_keys(Some(RetainedErasureKeys { ..keys }), &family),
        Ok(())
    );
    for malformed in [
        RetainedErasureKeys {
            actor_subject: Some("actor"),
            ..keys
        },
        RetainedErasureKeys {
            share_id: Some("foreign"),
            ..keys
        },
        RetainedErasureKeys {
            share_id: None,
            ..keys
        },
    ] {
        assert_eq!(
            retained_grant_keys(Some(malformed), &family),
            Err(ExecutionError::Corrupt)
        );
    }
    let control = doc! {"_id": "control"};
    let receipt = doc! {"_id": "receipt"};
    assert_eq!(retained_grant_pair::<bson::Document>(None, None), Ok(None));
    assert_eq!(
        retained_grant_pair(Some(&control), Some(&receipt)),
        Ok(Some((&control, &receipt)))
    );
    for (control, receipt) in [(Some(&control), None), (None, Some(&receipt))] {
        assert_eq!(
            retained_grant_pair(control, receipt),
            Err(ExecutionError::Corrupt)
        );
    }
    assert_eq!(check_retained_grant_origin(&family.origin, &family), Ok(()));
    assert_eq!(
        check_retained_grant_origin(&Digest::new(&"b".repeat(64)).unwrap(), &family),
        Err(ExecutionError::Corrupt)
    );
}

#[test]
fn retained_member_and_revocation_bind_attribution() {
    use cma_access::execution_erasure::{
        check_retained_member_target, check_retained_revocation_keys,
    };

    let sandbox = SandboxId("sandbox".into());
    let owner = ResourceOwner::Person {
        subject: SubjectId("owner".into()),
    };
    let actor = ResourceActor::Human {
        subject: SubjectId("actor".into()),
    };
    let operation = RevocationKeyV1 {
        operation_id: Digest::new(&"a".repeat(64)).unwrap(),
        family: GrantFamilyKey {
            origin: Digest::new(&"b".repeat(64)).unwrap(),
            share_id: OpaqueId::new("share").unwrap(),
            generation: Generation::new(1).unwrap(),
        },
        watermark: Generation::new(1).unwrap(),
    };
    let keys = RetainedErasureKeys {
        sandbox_id: "sandbox",
        owner_subject: Some("owner"),
        actor_subject: Some("actor"),
        share_id: Some("share"),
    };
    for target in [
        ResourceTarget::Sandbox {
            sandbox_id: sandbox.clone(),
        },
        ResourceTarget::Workspace {
            workspace_id: WorkspaceId("workspace".into()),
        },
        ResourceTarget::Worktree {
            worktree_id: WorktreeId("worktree".into()),
        },
        ResourceTarget::Agent {
            agent_id: AgentId("agent".into()),
        },
    ] {
        assert_eq!(check_retained_member_target(&keys, &target), Ok(()));
    }
    assert_eq!(
        check_retained_member_target(
            &keys,
            &ResourceTarget::Sandbox {
                sandbox_id: SandboxId("foreign".into())
            },
        ),
        Err(ExecutionError::Corrupt)
    );
    assert_eq!(
        check_retained_revocation_keys(&keys, &operation, &sandbox, &owner, &actor),
        Ok(())
    );
    for malformed in [
        RetainedErasureKeys {
            sandbox_id: "foreign",
            ..keys
        },
        RetainedErasureKeys {
            owner_subject: Some("foreign"),
            ..keys
        },
        RetainedErasureKeys {
            actor_subject: Some("foreign"),
            ..keys
        },
        RetainedErasureKeys {
            share_id: Some("foreign"),
            ..keys
        },
        RetainedErasureKeys {
            owner_subject: None,
            ..keys
        },
        RetainedErasureKeys {
            actor_subject: None,
            ..keys
        },
        RetainedErasureKeys {
            share_id: None,
            ..keys
        },
    ] {
        assert_eq!(
            check_retained_revocation_keys(&malformed, &operation, &sandbox, &owner, &actor),
            Err(ExecutionError::Corrupt)
        );
    }
    let organization = ResourceOwner::Organization {
        subject: SubjectId("owner".into()),
    };
    let trigger = ResourceActor::Trigger {
        subject: SubjectId("actor".into()),
        launch_id: LaunchId("launch".into()),
    };
    let organization_keys = RetainedErasureKeys {
        owner_subject: None,
        actor_subject: None,
        ..keys
    };
    assert_eq!(
        check_retained_revocation_keys(
            &organization_keys,
            &operation,
            &sandbox,
            &organization,
            &trigger
        ),
        Ok(())
    );
    assert_eq!(
        check_retained_revocation_keys(&keys, &operation, &sandbox, &organization, &trigger),
        Err(ExecutionError::Corrupt)
    );
}

#[test]
fn erasure_key_envelopes_preserve_legacy_rows_and_typed_attribution() {
    use cma_access::execution_erasure::{
        erasure_key_count_supported, erasure_key_field_supported, read_keys, ERASURE_KEYS,
    };

    let base = doc! {"_id": "member", "protocol": 1, "record": "retained"};
    assert!(matches!(read_keys(&base, base.clone()), Ok(None)));
    let mut candidate = base.clone();
    candidate.insert(
        ERASURE_KEYS,
        doc! {
            "sandbox_id": "sandbox",
            "actor_subject": "actor",
            "owner_subject": "owner",
            "share_id": "share",
        },
    );
    let keys = read_keys(&candidate, base.clone()).unwrap().unwrap();
    let retained = keys.retained_keys();
    assert_eq!(
        (
            retained.sandbox_id,
            retained.actor_subject,
            retained.owner_subject,
            retained.share_id,
        ),
        ("sandbox", Some("actor"), Some("owner"), Some("share"))
    );
    assert!(matches!(
        read_keys(
            &candidate,
            doc! {"_id": "another", "protocol": 1, "record": "retained"}
        ),
        Err(ExecutionError::Corrupt)
    ));
    let long = "é".repeat(65);
    let last = "é".repeat(64);
    assert!(erasure_key_count_supported(4));
    assert!(!erasure_key_count_supported(5));
    assert!(erasure_key_field_supported("actor_subject", Some(&last)));
    assert!(!erasure_key_field_supported("actor_subject", Some(&long)));
    assert!(!erasure_key_field_supported(
        "long_fieldname",
        Some("actor")
    ));
    assert!(!erasure_key_field_supported("actor_subject", None));
    for malformed in [
        doc! {"sandbox_id": "sandbox", "actor_subject": 7},
        doc! {"sandbox_id": "sandbox", "actor_subject": long},
        doc! {"sandbox_id": "sandbox", "extra": "unknown"},
        doc! {"actor_subject": "actor"},
        doc! {"sandbox_id": "sandbox", "actor_subject": "actor", "owner_subject": "owner", "share_id": "share", "extra": "e"},
    ] {
        candidate.insert(ERASURE_KEYS, malformed);
        assert!(matches!(
            read_keys(&candidate, base.clone()),
            Err(ExecutionError::Corrupt)
        ));
    }
    candidate.insert(ERASURE_KEYS, "wrong type");
    assert!(matches!(
        read_keys(&candidate, base),
        Err(ExecutionError::Corrupt)
    ));
}

#[test]
fn retained_basis_checks_actor_share_and_owner_digest() {
    use cma_access::execution_erasure::{check_retained_erasure_owner, retained_erasure_basis};
    use cma_runtime_wire::resource_execution_protocol::{GrantKey, IndependentAuthorityV1};

    let expected = Digest::new(&"a".repeat(64)).unwrap();
    let actor_digest = Digest::new(&"b".repeat(64)).unwrap();
    let generation = Generation::new(1).unwrap();
    let owner_basis = ExecutionBasisV1::IndependentOwner {
        owner: expected.clone(),
        actor: actor_digest.clone(),
        target_ancestry: expected.clone(),
        capability: ProtectedCapability::Prompt,
    };
    let personal = RetainedErasureKeys {
        sandbox_id: "sandbox",
        owner_subject: Some("owner"),
        actor_subject: Some("owner"),
        share_id: None,
    };
    let checked = retained_erasure_basis(&personal, &owner_basis)
        .unwrap()
        .unwrap();
    assert_eq!((checked.subject, checked.expected), ("owner", &expected));
    assert_eq!(check_retained_erasure_owner(&checked, &expected), Ok(()));
    assert_eq!(
        check_retained_erasure_owner(&checked, &actor_digest),
        Err(ExecutionError::Corrupt)
    );
    for rejected in [
        RetainedErasureKeys {
            actor_subject: None,
            ..personal
        },
        RetainedErasureKeys {
            actor_subject: Some("other"),
            ..personal
        },
        RetainedErasureKeys {
            owner_subject: None,
            ..personal
        },
        RetainedErasureKeys {
            share_id: Some("unexpected"),
            ..personal
        },
    ] {
        assert!(matches!(
            retained_erasure_basis(&rejected, &owner_basis),
            Err(ExecutionError::Corrupt)
        ));
    }

    let without_actor = RetainedErasureKeys {
        actor_subject: None,
        ..personal
    };
    let binding = ExecutionBasisV1::Independent {
        authority: IndependentAuthorityV1::ExternalBinding {
            binding: actor_digest.clone(),
            generation,
        },
        owner: expected.clone(),
        actor: actor_digest.clone(),
        target_ancestry: expected.clone(),
        capability: ProtectedCapability::Prompt,
    };
    let binding_owner = retained_erasure_basis(&without_actor, &binding)
        .unwrap()
        .unwrap();
    assert_eq!(
        (binding_owner.subject, binding_owner.expected),
        ("owner", &expected)
    );
    let operator = ExecutionBasisV1::Independent {
        authority: IndependentAuthorityV1::GlobalOperator,
        owner: expected.clone(),
        actor: actor_digest.clone(),
        target_ancestry: expected.clone(),
        capability: ProtectedCapability::Prompt,
    };
    assert!(matches!(
        retained_erasure_basis(&without_actor, &operator),
        Err(ExecutionError::Corrupt)
    ));
    assert!(matches!(
        retained_erasure_basis(
            &RetainedErasureKeys {
                owner_subject: None,
                ..personal
            },
            &operator
        ),
        Ok(None)
    ));

    let share = ExecutionBasisV1::Share {
        grant: GrantKey {
            family: GrantFamilyKey {
                origin: expected.clone(),
                share_id: OpaqueId::new("share").unwrap(),
                generation,
            },
            share_revision: generation,
            target_ancestry: expected,
            capability: ProtectedCapability::Prompt,
            policy_revision: generation,
            actor: actor_digest,
        },
    };
    let shared = RetainedErasureKeys {
        share_id: Some("share"),
        ..personal
    };
    assert!(matches!(retained_erasure_basis(&shared, &share), Ok(None)));
    for rejected in [
        RetainedErasureKeys {
            share_id: None,
            ..shared
        },
        RetainedErasureKeys {
            share_id: Some("foreign"),
            ..shared
        },
        RetainedErasureKeys {
            actor_subject: None,
            ..shared
        },
    ] {
        assert!(matches!(
            retained_erasure_basis(&rejected, &share),
            Err(ExecutionError::Corrupt)
        ));
    }
}

#[test]
fn retained_erasure_keys_enforce_personal_scope() {
    let personal = RetainedErasureKeys {
        sandbox_id: "sbx_a",
        owner_subject: Some("owner_a"),
        actor_subject: Some("actor_b"),
        share_id: Some("grant_a"),
    };
    let organization = RetainedErasureKeys {
        owner_subject: None,
        ..personal
    };
    assert!(owns_erasure_sandbox(
        &personal,
        "owner_a",
        &["sbx_b", "sbx_a"]
    ));
    assert!(!owns_erasure_sandbox(&personal, "owner_a", &["sbx_b"]));
    assert!(!owns_erasure_sandbox(
        &personal,
        "actor_b",
        &["sbx_b", "sbx_a"]
    ));
    assert!(!owns_erasure_sandbox(&organization, "actor_b", &["sbx_a"]));
    assert!(matches_erasure_actor(&personal, "actor_b", &["sbx_b"]));
    assert!(!matches_erasure_actor(
        &personal,
        "actor_b",
        &["sbx_b", "sbx_a"]
    ));
    assert!(!matches_erasure_actor(&personal, "owner_a", &["sbx_b"]));
    assert!(!matches_erasure_actor(&organization, "actor_b", &[]));

    let no_actor = RetainedErasureKeys {
        actor_subject: None,
        ..personal
    };
    assert!(!matches_erasure_actor(&no_actor, "actor_b", &[]));
    assert!(same_erasure_scope(&personal, &no_actor));
    assert!(!same_erasure_scope(&personal, &organization));
    for foreign in [
        RetainedErasureKeys {
            sandbox_id: "sbx_b",
            ..personal
        },
        RetainedErasureKeys {
            owner_subject: Some("owner_b"),
            ..personal
        },
        RetainedErasureKeys {
            share_id: Some("grant_b"),
            ..personal
        },
        RetainedErasureKeys {
            share_id: None,
            ..personal
        },
    ] {
        assert!(!same_erasure_scope(&personal, &foreign));
        assert!(!same_erasure_scope(&foreign, &personal));
    }
    let unshared_organization = RetainedErasureKeys {
        share_id: None,
        ..organization
    };
    assert!(same_erasure_scope(
        &unshared_organization,
        &unshared_organization
    ));
}

#[test]
fn erasure_checks_corruption_before_settlement_and_requires_the_full_count() {
    let registration = Digest::new(&"a".repeat(64)).unwrap();
    let foreign = Digest::new(&"b".repeat(64)).unwrap();
    let generation = Generation::new(1).unwrap();
    let identity = |value| OpaqueId::new(value).unwrap();
    let execution = ExecutionKey {
        command_id: identity("command"),
        command_fingerprint: registration.clone(),
        dispatch_sequence: generation,
        prompt_id: identity("prompt"),
        turn_id: identity("turn"),
        agent_id: identity("agent"),
        receiver: ReceiverKey {
            kind: ReceiverKind::Runtime,
            instance: identity("receiver"),
            incarnation: registration.clone(),
            boot: identity("boot"),
        },
        attempt: generation,
    };
    let basis = ExecutionBasisV1::IndependentOwner {
        owner: registration.clone(),
        actor: registration.clone(),
        target_ancestry: registration.clone(),
        capability: ProtectedCapability::Prompt,
    };
    let wrong_basis = ExecutionBasisV1::IndependentOwner {
        owner: foreign.clone(),
        actor: registration.clone(),
        target_ancestry: registration.clone(),
        capability: ProtectedCapability::Prompt,
    };
    let key = MemberKey::Execution {
        execution: execution.clone(),
    };
    let effect = ErasureEffectIdentity {
        registration: &registration,
        grant: &basis,
        execution: &execution,
    };
    let member = ErasureMemberIdentity {
        registration: &registration,
        basis: &basis,
        member: &key,
        effect_count: 128,
    };
    let wrong_boot = ExecutionKey {
        receiver: ReceiverKey {
            boot: identity("other-boot"),
            ..execution.receiver.clone()
        },
        ..execution.clone()
    };
    for other in [
        ErasureEffectIdentity {
            registration: &foreign,
            ..effect
        },
        ErasureEffectIdentity {
            grant: &wrong_basis,
            ..effect
        },
        ErasureEffectIdentity {
            execution: &wrong_boot,
            ..effect
        },
    ] {
        assert_eq!(
            erasure_effect(other, member, true, 128, 128, Some(EffectOutcome::Rejected)),
            ErasureEffect::Corrupt
        );
    }
    for outcome in [
        None,
        Some(EffectOutcome::Prepared),
        Some(EffectOutcome::Submitted),
        Some(EffectOutcome::SubmissionUnknown),
        Some(EffectOutcome::ReconciliationRequired),
    ] {
        assert_eq!(
            erasure_effect(effect, member, true, 128, 128, outcome),
            ErasureEffect::Retained
        );
        assert_eq!(
            erasure_effect(effect, member, false, 128, 128, outcome),
            ErasureEffect::Corrupt
        );
    }
    for outcome in [EffectOutcome::CommitConfirmed, EffectOutcome::Rejected] {
        assert_eq!(
            erasure_effect(effect, member, true, 128, 128, Some(outcome)),
            ErasureEffect::Settled
        );
        assert_eq!(
            erasure_effect(effect, member, true, 127, 128, Some(outcome)),
            ErasureEffect::Corrupt
        );
        assert_eq!(
            erasure_effect(effect, member, true, 129, 129, Some(outcome)),
            ErasureEffect::Corrupt
        );
    }
    assert!(erasure_effects_complete(0, 0));
    assert!(erasure_effects_complete(128, 128));
    assert!(!erasure_effects_complete(127, 128));
    assert!(!erasure_effects_complete(129, 128));
}

#[test]
fn member_removal_and_family_scans_keep_their_scope_and_bounds() {
    let family = GrantFamilyKey {
        origin: Digest::new(&"e".repeat(64)).unwrap(),
        share_id: OpaqueId::new("grant_a").unwrap(),
        generation: Generation::new(3).unwrap(),
    };
    for has_permit in [false, true] {
        let owned = member_erasure(true, Some(&family), has_permit);
        assert!(matches!(owned, MemberErasure::Family(key) if std::ptr::eq(key, &family)));
        assert_eq!(
            member_erasure(false, Some(&family), has_permit),
            MemberErasure::Individual {
                record_barrier: true
            }
        );
        assert_eq!(
            member_erasure(true, None, has_permit),
            MemberErasure::Individual {
                record_barrier: false
            }
        );
    }
    assert_eq!(member_erasure(false, None, true), MemberErasure::Retained);
    assert_eq!(
        member_erasure(false, None, false),
        MemberErasure::Individual {
            record_barrier: false
        }
    );

    for (seen, expected) in [(0, true), (255, true), (256, false), (257, false)] {
        let scan = erasure_family_scan(seen);
        assert_eq!(scan.query_limit, 257);
        assert_eq!(scan.accepts_row, expected);
    }
    assert!(erasure_family_count_matches(0, 0, true));
    assert!(erasure_family_count_matches(64, 64, true));
    assert!(!erasure_family_count_matches(63, 64, true));
    assert!(erasure_family_count_matches(63, 64, false));
    assert!(!erasure_family_count_matches(65, 64, true));
    assert!(!erasure_family_count_matches(65, 64, false));
}

#[test]
fn family_evidence_checks_generation_and_required_operations() {
    let operation_origin = Digest::new(&"b".repeat(64)).unwrap();
    let control = GrantFamilyKey {
        origin: Digest::new(&"a".repeat(64)).unwrap(),
        share_id: OpaqueId::new("share").unwrap(),
        generation: Generation::new(3).unwrap(),
    };
    let mut operation = RevocationKeyV1 {
        operation_id: Digest::new(&"c".repeat(64)).unwrap(),
        family: control.clone(),
        watermark: Generation::new(7).unwrap(),
    };
    assert!(erasure_operation_has_origin(&operation, &control));
    operation.family.origin = operation_origin;
    assert!(!erasure_operation_has_origin(&operation, &control));

    let current = GrantFamilyKey {
        origin: Digest::new(&"a".repeat(64)).unwrap(),
        share_id: OpaqueId::new("share_a").unwrap(),
        generation: Generation::new(3).unwrap(),
    };
    let earlier = GrantFamilyKey {
        generation: Generation::new(2).unwrap(),
        ..current.clone()
    };
    assert_eq!(
        erasure_member_generation(&current, &current),
        ErasureMemberGeneration::Current
    );
    assert_eq!(
        erasure_member_generation(&earlier, &current),
        ErasureMemberGeneration::Earlier
    );
    for foreign in [
        GrantFamilyKey {
            generation: Generation::new(4).unwrap(),
            ..current.clone()
        },
        GrantFamilyKey {
            origin: Digest::new(&"b".repeat(64)).unwrap(),
            ..current.clone()
        },
        GrantFamilyKey {
            share_id: OpaqueId::new("share_b").unwrap(),
            ..current.clone()
        },
    ] {
        assert_eq!(
            erasure_member_generation(&foreign, &current),
            ErasureMemberGeneration::Foreign
        );
    }

    let operations = ["done".to_owned(), "last".to_owned()];
    assert!(erasure_operation_observed(None, &[]));
    assert!(!erasure_operation_observed(Some("last"), &[]));
    assert!(erasure_operation_observed(Some("done"), &operations));
    assert!(erasure_operation_observed(Some("last"), &operations));
    assert!(!erasure_operation_observed(Some("missing"), &operations));
    assert!(!erasure_operation_observed(Some("las"), &operations));
}

#[test]
fn erase_refuses_mismatched_write_and_delete_counts() {
    assert!(erasure_barrier_updated(1));
    assert!(!erasure_barrier_updated(0));
    assert!(!erasure_barrier_updated(2));
    for (removed, expected, accepted) in [
        (0, 0, true),
        (128, 128, true),
        (127, 128, false),
        (129, 128, false),
    ] {
        assert_eq!(erasure_effects_deleted(removed, expected), accepted);
        assert_eq!(erasure_ids_deleted(removed, expected as usize), accepted);
    }
}

#[test]
fn erasure_barrier_requires_completion_and_the_exact_request_and_epoch() {
    let epoch = Generation::new(7).unwrap();
    let stale = Generation::new(6).unwrap();
    let registration = Digest::new(&"a".repeat(64)).unwrap();
    let other_registration = Digest::new(&"b".repeat(64)).unwrap();
    let expected = BarrierRequestV1 {
        protocol: PROTOCOL_VERSION,
        revocation: RevocationKeyV1 {
            operation_id: registration.clone(),
            family: GrantFamilyKey {
                origin: registration.clone(),
                share_id: OpaqueId::new("share").unwrap(),
                generation: epoch,
            },
            watermark: epoch,
        },
        member: MemberKey::Release {
            release: ReleaseKey {
                response_id: OpaqueId::new("response").unwrap(),
                content_fingerprint: registration.clone(),
                receiver: ReceiverKey {
                    kind: ReceiverKind::ReleaseProducer,
                    instance: OpaqueId::new("receiver").unwrap(),
                    incarnation: registration.clone(),
                    boot: OpaqueId::new("boot").unwrap(),
                },
            },
        },
        registration,
        reason: StopReason::ShareRevoked,
    };
    let foreign_registration = BarrierRequestV1 {
        registration: other_registration,
        ..expected.clone()
    };
    let foreign_reason = BarrierRequestV1 {
        reason: StopReason::Recovery,
        ..expected.clone()
    };
    let mut foreign_watermark = expected.clone();
    foreign_watermark.revocation.watermark = stale;
    assert!(erasure_barrier_matches(
        epoch,
        epoch,
        Some(&expected),
        &expected,
        true
    ));
    assert!(!erasure_barrier_matches(
        stale,
        epoch,
        Some(&expected),
        &expected,
        true
    ));
    assert!(!erasure_barrier_matches(
        epoch,
        epoch,
        Some(&expected),
        &expected,
        false
    ));
    assert!(!erasure_barrier_matches(
        epoch, epoch, None, &expected, true
    ));
    for foreign in [&foreign_registration, &foreign_reason, &foreign_watermark] {
        assert!(!erasure_barrier_matches(
            epoch,
            epoch,
            Some(foreign),
            &expected,
            true
        ));
    }
}

#[test]
fn every_attribution_field_must_be_supported() {
    use cma_access::execution_erasure::erasure_key_fields_supported;

    let long = "a".repeat(129);
    let field = ("actor_subject", Some("actor"));
    assert!(erasure_key_fields_supported(&[]));
    assert!(erasure_key_fields_supported(&[field; 4]));
    assert!(!erasure_key_fields_supported(&[field; 5]));
    for refused in [
        ("actor_subject", None),
        ("actor_subject", Some(long.as_str())),
        ("long_fieldname", Some("actor")),
    ] {
        assert!(!erasure_key_fields_supported(&[refused, field]));
        assert!(!erasure_key_fields_supported(&[field, field, refused]));
    }
}

#[test]
fn a_scanned_row_needs_its_scope_and_its_operation() {
    let family = RetainedErasureKeys {
        sandbox_id: "sbx_a",
        owner_subject: Some("owner_a"),
        actor_subject: Some("actor_a"),
        share_id: Some("grant_a"),
    };
    let opposite = RetainedErasureKeys {
        sandbox_id: "sbx_b",
        ..family
    };
    let operations = ["closed".to_owned()];
    assert!(erasure_member_removable(
        &family,
        &family,
        Some("closed"),
        &operations
    ));
    assert!(erasure_member_removable(
        &family,
        &family,
        None,
        &operations
    ));
    // The matching operation does not replace the scope, and the scope does not replace the operation.
    assert!(!erasure_member_removable(
        &opposite,
        &family,
        Some("closed"),
        &operations
    ));
    assert!(!erasure_member_removable(
        &family,
        &family,
        Some("missing"),
        &operations
    ));
    assert!(!erasure_member_removable(
        &family,
        &family,
        Some("closed"),
        &[]
    ));

    let control = GrantFamilyKey {
        origin: Digest::new(&"a".repeat(64)).unwrap(),
        share_id: OpaqueId::new("share_a").unwrap(),
        generation: Generation::new(3).unwrap(),
    };
    let operation = |origin: &str| RevocationKeyV1 {
        family: GrantFamilyKey {
            origin: Digest::new(&origin.repeat(64)).unwrap(),
            ..control.clone()
        },
        operation_id: Digest::new(&"c".repeat(64)).unwrap(),
        watermark: Generation::new(7).unwrap(),
    };
    let own = operation("a");
    assert_eq!(
        erasure_operation_removable(&own, &control, || Ok::<_, u8>(true)),
        Ok(true)
    );
    assert_eq!(
        erasure_operation_removable(&own, &control, || Ok::<_, u8>(false)),
        Ok(false)
    );
    assert_eq!(
        erasure_operation_removable(&own, &control, || Err(3_u8)),
        Err(3)
    );
    assert_eq!(
        erasure_operation_removable(&operation("b"), &control, || -> Result<bool, u8> {
            panic!("the scope is read only behind the origin")
        }),
        Ok(false)
    );
}
