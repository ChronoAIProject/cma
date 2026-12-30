use bson::doc;
use cma_access::{
    execution_erasure::{
        attribution_document, erasure_effect, erasure_effects_complete, matches_erasure_actor,
        owns_erasure_sandbox, same_erasure_scope, ErasureEffect, RetainedErasureKeys,
    },
    revocations::ExecutionError,
};
use cma_runtime_wire::resource_execution_protocol::{EffectOutcome, OpaqueId, ProtocolError};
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
    assert!(owns_erasure_sandbox(&personal, "owner_a", true));
    assert!(!owns_erasure_sandbox(&personal, "owner_a", false));
    assert!(!owns_erasure_sandbox(&personal, "actor_b", true));
    assert!(!owns_erasure_sandbox(&organization, "actor_b", true));
    assert!(matches_erasure_actor(&personal, "actor_b", false));
    assert!(!matches_erasure_actor(&personal, "actor_b", true));
    assert!(!matches_erasure_actor(&personal, "owner_a", false));
    assert!(!matches_erasure_actor(&organization, "actor_b", false));

    let no_actor = RetainedErasureKeys {
        actor_subject: None,
        ..personal
    };
    assert!(!matches_erasure_actor(&no_actor, "actor_b", false));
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
    for outcome in [
        None,
        Some(EffectOutcome::Prepared),
        Some(EffectOutcome::Submitted),
        Some(EffectOutcome::SubmissionUnknown),
        Some(EffectOutcome::ReconciliationRequired),
    ] {
        assert_eq!(
            erasure_effect(true, true, 128, 128, 128, outcome),
            ErasureEffect::Retained
        );
        assert_eq!(
            erasure_effect(true, false, 128, 128, 128, outcome),
            ErasureEffect::Corrupt
        );
    }
    for outcome in [EffectOutcome::CommitConfirmed, EffectOutcome::Rejected] {
        assert_eq!(
            erasure_effect(true, true, 128, 128, 128, Some(outcome)),
            ErasureEffect::Settled
        );
        assert_eq!(
            erasure_effect(false, true, 128, 128, 128, Some(outcome)),
            ErasureEffect::Corrupt
        );
        assert_eq!(
            erasure_effect(true, true, 127, 128, 128, Some(outcome)),
            ErasureEffect::Corrupt
        );
        assert_eq!(
            erasure_effect(true, true, 129, 129, 128, Some(outcome)),
            ErasureEffect::Corrupt
        );
    }
    assert!(erasure_effects_complete(0, 0));
    assert!(erasure_effects_complete(128, 128));
    assert!(!erasure_effects_complete(127, 128));
    assert!(!erasure_effects_complete(129, 128));
}
