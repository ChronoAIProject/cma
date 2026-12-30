use bson::doc;
use cma_access::{
    execution_erasure::{
        attribution_document, erasure_barrier_matches, erasure_barrier_updated, erasure_effect,
        erasure_effects_complete, erasure_effects_deleted, erasure_family_count_matches,
        erasure_family_scan, erasure_ids_deleted, erasure_member_generation,
        erasure_operation_has_origin, erasure_operation_observed, matches_erasure_actor,
        member_erasure, owns_erasure_sandbox, same_erasure_scope, ErasureEffect,
        ErasureEffectIdentity, ErasureMemberGeneration, ErasureMemberIdentity, MemberErasure,
        RetainedErasureKeys,
    },
    revocations::ExecutionError,
};
use cma_runtime_wire::resource_execution_protocol::{
    BarrierRequestV1, Digest, EffectOutcome, ExecutionBasisV1, ExecutionKey, Generation,
    GrantFamilyKey, MemberKey, OpaqueId, ProtectedCapability, ProtocolError, ReceiverKey,
    ReceiverKind, ReleaseKey, RevocationKeyV1, StopReason, PROTOCOL_VERSION,
};
use cma_types::{resource_access::ResourceOwner, SubjectId};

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
