use super::*;
use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCredentialSource, SandboxServiceGrant, SandboxServiceScopeRevision,
};
use std::time::Duration;

#[test]
fn retained_material_replay_keeps_the_original_refusal_order() {
    let mut sandbox = crate::sandbox::credential::tests::sandbox();
    let issued = "2026-09-05T00:00:00Z";
    let expires = "2026-09-05T00:00:01Z";
    let now = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(issued).unwrap());
    let before_epoch = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    sandbox.credential.reaches = ["z", "ab", "z", ""].map(ServiceId::new).to_vec();
    sandbox.credential.service_grants = [(["é", "a", "z"], 1), (["é", "A", "日本"], 9)]
        .into_iter()
        .map(
            |(services, credential_generation_floor)| SandboxServiceGrant {
                services: services.map(ServiceId::new).to_vec(),
                authorized_by: sandbox.owner.clone(),
                authorized_at: issued.into(),
                credential_generation_floor,
            },
        )
        .collect();
    assert_eq!(
        sandbox.credential.effective_reaches(),
        ["", "A", "a", "ab", "z", "é", "日本"].map(ServiceId::new)
    );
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
    let mut successor = operation.clone();
    successor.lease = successor
        .lease
        .take_over("successor".into(), 6_100)
        .unwrap();
    assert_ne!(successor.lease.op_fence, intent.original_fence);
    assert!(replay_material(
        material.clone(),
        &sandbox,
        Some(CredentialIssuanceFence::Create(&successor)),
        &intent,
        now,
    )
    .is_ok());
    let active = CredentialMaintenanceGrant {
        member: "fixture-manager".into(),
        owner_epoch: 1,
        generation: 1,
        boot_id: "fixture-runtime".into(),
        write_fence: 1,
        lease_until_ms: 10_000,
    };
    assert!(replay_material(
        material.clone(),
        &sandbox,
        Some(CredentialIssuanceFence::Active(&active)),
        &intent,
        before_epoch,
    )
    .is_ok());
    let mut foreign_source = material.clone();
    foreign_source.source = SandboxCredentialSource::Binding {
        binding_id: "other-binding".into(),
        tool_endpoint: None,
    };
    assert_eq!(
        replay_material(foreign_source, &sandbox, create, &intent, before_epoch).unwrap_err(),
        CredentialError::Security("credential custody crossed its owner boundary".into())
    );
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
    let scope_services = ["é", "", "é", "a"].map(ServiceId::new);
    sandbox.credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 1,
        services: scope_services.to_vec(),
        connection: None,
        authorized_by: sandbox.owner.clone(),
        authorized_at: issued.into(),
        credential_generation_floor: 1,
        runtime: RuntimeBinding {
            boot_id: None,
            runtime_id: "fixture-runtime".into(),
            runtime_version: "fixture-image".into(),
            provision_generation: Some(1),
            bound_at: issued.into(),
        },
        runtime_services: Vec::new(),
    });
    assert_eq!(sandbox.credential.effective_reaches(), scope_services);
    assert_eq!(
        replay_material(material.clone(), &sandbox, create, &intent, now).unwrap_err(),
        CredentialError::Uncertain
    );
    let mut scoped = material.clone();
    scoped.authority.grant_fingerprint = admitted(&scope_services).unwrap();
    assert!(replay_material(scoped, &sandbox, create, &intent, now).is_ok());
    sandbox
        .credential
        .service_scope
        .as_mut()
        .unwrap()
        .services
        .clear();
    assert!(sandbox.credential.effective_reaches().is_empty());
    sandbox.credential.service_scope = None;
    let mut different_grant = material;
    different_grant.authority.grant_fingerprint = "b".repeat(64);
    assert_eq!(
        replay_material(different_grant, &sandbox, revive, &intent, now).unwrap_err(),
        CredentialError::Uncertain
    );
}

#[test]
fn supplied_material_requires_the_exact_digest_and_source_authority() {
    use sha2::{Digest, Sha256};

    let sandbox = crate::sandbox::credential::tests::sandbox();
    let value = SecretValue::new("fixture-material".into());
    let digest = format!("{:x}", Sha256::digest(value.expose().as_bytes()));
    let material = CredentialMaterial {
        source: SandboxCredentialSource::Provided {
            key_sha256: digest.clone(),
        },
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: format!("provided-{digest}"),
            provider_state_version: 1,
            issued_at: "2026-09-05T00:00:00Z".into(),
            expires_at: String::new(),
            grant_fingerprint: "a".repeat(64),
        },
        value,
        github_route: None,
    };
    assert!(material.matches_source());
    let mut wrong_value = material.clone();
    wrong_value.value = SecretValue::new("different-value".into());
    assert!(!wrong_value.matches_source());
    let mut wrong_version = material.clone();
    wrong_version.authority.provider_state_version = 2;
    assert!(!wrong_version.matches_source());
    let mut wrong_id = material.clone();
    wrong_id.authority.provider_key_id = format!("provided-{}", "b".repeat(64));
    assert!(!wrong_id.matches_source());
    let mut bound = material;
    bound.source = SandboxCredentialSource::Binding {
        binding_id: "binding_id".into(),
        tool_endpoint: Some("https://example.invalid".into()),
    };
    assert!(bound.matches_source());
    for endpoint in [
        "https://example.invalid/path with whitespace",
        "https://example.invalid/a\u{2003}b",
        "https://example.invalid/printable\u{1}",
    ] {
        bound.source = SandboxCredentialSource::Binding {
            binding_id: "binding_id".into(),
            tool_endpoint: Some(endpoint.into()),
        };
        assert!(!bound.matches_source(), "{endpoint:?}");
    }
}

#[test]
fn connection_qualification_uses_the_exact_retained_route() {
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, ServiceConnectionSelection,
    };
    use layer3_adapter::{GithubCredentialRoute, GithubRepositoryScope, GithubRepositoryScopeNeed};

    let mut sandbox = crate::sandbox::credential::tests::sandbox();
    let github = ServiceId::new(crate::trigger::GITHUB_SERVICE);
    sandbox.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: github.clone(),
                connection_id: "selected".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "owner/repo".into(),
        },
    };
    let mut material = CredentialMaterial {
        source: sandbox.credential.source.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "managed".into(),
            provider_state_version: 1,
            issued_at: "2026-09-05T00:00:00Z".into(),
            expires_at: "2026-09-05T00:00:01Z".into(),
            grant_fingerprint: "a".repeat(64),
        },
        value: SecretValue::new("fixture-material".into()),
        github_route: None,
    };
    assert!(!material.matches_connection(&sandbox));
    let route = GithubCredentialRoute {
        service_id: "selected".into(),
        catalog_id: "catalog".into(),
        other_services: Vec::new(),
        repository_scope: Some(GithubRepositoryScope {
            repository: "owner/repo".into(),
            required_scope: GithubRepositoryScopeNeed::Repo,
            manage_url: "https://example.invalid/keys/selected".into(),
        }),
    };
    material.github_route = Some(route.clone());
    assert!(material.matches_connection(&sandbox));

    let mut wrong_repository = route.clone();
    wrong_repository
        .repository_scope
        .as_mut()
        .unwrap()
        .repository = "owner/other".into();
    assert!(wrong_repository.is_valid());
    material.github_route = Some(wrong_repository);
    assert!(!material.matches_connection(&sandbox));

    let mut wrong_scope = route.clone();
    wrong_scope
        .repository_scope
        .as_mut()
        .unwrap()
        .required_scope = GithubRepositoryScopeNeed::PublicRepo;
    assert!(wrong_scope.is_valid());
    material.github_route = Some(wrong_scope);
    assert!(!material.matches_connection(&sandbox));

    material.github_route = Some(route);
    sandbox.credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 1,
        services: vec![github.clone()],
        connection: None,
        authorized_by: sandbox.owner.clone(),
        authorized_at: "2026-09-05T00:00:00Z".into(),
        credential_generation_floor: 1,
        runtime: RuntimeBinding {
            boot_id: None,
            runtime_id: "fixture-runtime".into(),
            runtime_version: "fixture-image".into(),
            provision_generation: Some(1),
            bound_at: "2026-09-05T00:00:00Z".into(),
        },
        runtime_services: Vec::new(),
    });
    assert!(!material.matches_connection(&sandbox));
    material.github_route = None;
    assert!(material.matches_connection(&sandbox));
    sandbox
        .credential
        .service_scope
        .as_mut()
        .unwrap()
        .connection = Some(ServiceConnectionSelection {
        service: github,
        connection_id: "replacement".into(),
    });
    material.github_route = Some(GithubCredentialRoute {
        service_id: "replacement".into(),
        catalog_id: "catalog".into(),
        other_services: Vec::new(),
        repository_scope: None,
    });
    assert!(material.matches_connection(&sandbox));
}

#[test]
fn issuance_custody_error_keeps_the_exact_class_and_detail() {
    assert_eq!(
        custody_error(CredentialCustodyError::Unavailable(
            "retry the visible detail".into()
        )),
        CredentialError::Unavailable("retry the visible detail".into()),
    );
    assert_eq!(
        custody_error(CredentialCustodyError::Duplicate),
        CredentialError::Unavailable("credential generation conflict".into()),
    );
    assert_eq!(
        custody_error(CredentialCustodyError::Corrupt("invalid stored row".into())),
        CredentialError::Security("invalid stored row".into()),
    );
}
