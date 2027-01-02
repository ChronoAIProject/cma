use super::*;
use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use std::time::Duration;

#[test]
fn retained_material_replay_keeps_the_original_refusal_order() {
    let sandbox = crate::sandbox::credential::tests::sandbox();
    let issued = "2026-09-05T00:00:00Z";
    let expires = "2026-09-05T00:00:01Z";
    let now = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(issued).unwrap());
    let before_epoch = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    let material = CredentialMaterial {
        source: sandbox.credential.source.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture-provider".into(),
            provider_state_version: 1,
            issued_at: issued.into(),
            expires_at: expires.into(),
            grant_fingerprint: admitted(&sandbox.credential.effective_reaches()).unwrap(),
        },
        value: SecretValue::new("fixture-material".into()),
        github_route: None,
    };
    let operation = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-create".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "fixture-manager".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let intent = CredentialIssuance {
        operation_id: operation.lease.op_id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "fixture-provider".into(),
            request_digest: "a".repeat(64),
        },
        owner_authority: None,
        original_holder: "fixture-manager".into(),
        original_fence: operation.lease.originating_fence(),
        created_at: issued.into(),
        next_check_at: expires.into(),
        state: IssuanceState::Accepted,
    };
    let mut provision_operation = operation.clone();
    provision_operation.lease.op_kind = MajorOpKind::ProvisionSandbox;
    let mut revive_operation = operation.clone();
    revive_operation.lease.op_kind = MajorOpKind::ReviveSandbox;
    let create = Some(CredentialIssuanceFence::Create(&operation));
    let provision = Some(CredentialIssuanceFence::Create(&provision_operation));
    let revive = Some(CredentialIssuanceFence::Revive(&revive_operation));
    for fence in [create, provision, revive] {
        let accepted = replay_material(material.clone(), &sandbox, fence, &intent, now).unwrap();
        assert_eq!(accepted.authority, material.authority);
        assert_eq!(accepted.value.expose(), material.value.expose());
    }
    let mut foreign = material.clone();
    foreign.owner = SubjectId::new("another-owner");
    assert_eq!(
        replay_material(foreign, &sandbox, create, &intent, before_epoch).unwrap_err(),
        CredentialError::Security("credential custody crossed its owner boundary".into())
    );
    assert_eq!(
        replay_material(material.clone(), &sandbox, create, &intent, before_epoch).unwrap_err(),
        CredentialError::Uncertain
    );
    assert!(replay_material(material.clone(), &sandbox, None, &intent, before_epoch).is_ok());
    assert_eq!(
        replay_material(
            material.clone(),
            &sandbox,
            create,
            &intent,
            now + Duration::from_secs(1)
        )
        .unwrap_err(),
        CredentialError::Uncertain
    );
    let mut different_grant = material;
    different_grant.authority.grant_fingerprint = "b".repeat(64);
    assert_eq!(
        replay_material(different_grant, &sandbox, revive, &intent, now).unwrap_err(),
        CredentialError::Uncertain
    );
}
