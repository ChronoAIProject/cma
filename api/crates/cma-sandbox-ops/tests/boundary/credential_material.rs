use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_sandbox_ops::credential_material::{CredentialIssuance, IssuanceIdentity, IssuanceState};
use cma_sandbox_ops::credential_material_rules::*;
use layer3_adapter::{GithubRepositoryScopeNeed, PlatformServiceRoute};

#[test]
fn github_connection_matches_rule() {
    assert!(github_connection_matches("api-github", "one", "one"));
    assert!(!github_connection_matches("github", "one", "one"));
    assert!(!github_connection_matches("api-github", "one", "other"));
}

#[test]
fn credential_connection_rule() {
    use CredentialRouteCheck::*;
    let selected = Some(("api-github", "one"));
    assert_eq!(credential_connection(None, None), Absent);
    assert_eq!(credential_connection(selected, Some("one")), Validate);
    assert_eq!(credential_connection(selected, Some("other")), Refuse);
    assert_eq!(credential_connection(selected, None), Refuse);
    assert_eq!(credential_connection(None, Some("one")), Refuse);
    assert_eq!(
        credential_connection(Some(("github", "one")), Some("one")),
        Refuse
    );
}

#[test]
fn repository_scope_matches_rule() {
    use GithubRepositoryScopeNeed::{PublicRepo, Repo};
    use RepositoryRequirement::{PrivateRepositoryRead, PublicRepositoryWrite};
    let binding = |repository, requirement| {
        Some(RepositoryBinding {
            repository,
            requirement,
        })
    };
    assert!(repository_scope_matches(None, None));
    assert!(repository_scope_matches(
        binding("owner/repo", PublicRepositoryWrite),
        Some(("owner/repo", PublicRepo))
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", PublicRepositoryWrite),
        Some(("owner/repo", Repo))
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", PublicRepositoryWrite),
        Some(("foreign/repo", PublicRepo))
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", PublicRepositoryWrite),
        None
    ));
    assert!(!repository_scope_matches(None, Some(("owner/repo", Repo))));
    assert!(repository_scope_matches(
        binding("owner/repo", PrivateRepositoryRead),
        Some(("owner/repo", Repo))
    ));
}

#[test]
fn credential_route_allowed_rule() {
    use CredentialRouteCheck::*;
    use CredentialSourceIdentity::*;
    let supplied = Provided { digest: "fixture" };
    assert_eq!(credential_route_allowed(Managed, true), Validate);
    assert_eq!(credential_route_allowed(supplied, true), Refuse);
    assert_eq!(credential_route_allowed(Managed, false), Absent);
    assert_eq!(credential_route_allowed(supplied, false), Absent);
}

#[test]
fn credential_digest_check_rule() {
    use CredentialDigestCheck::*;
    use CredentialSourceIdentity::*;
    assert_eq!(credential_digest_check(Managed, "receipt"), NoDigest);
    assert_eq!(
        credential_digest_check(
            Binding {
                id: "scope",
                endpoint: None
            },
            "receipt"
        ),
        Receipt("receipt")
    );
    assert_eq!(
        credential_digest_check(Provided { digest: "bare" }, "receipt"),
        Bare("bare")
    );
}

#[test]
fn delivery_material_requires_qualified_exact_authority() {
    let authority = CredentialAuthorityIdentity {
        generation: 7,
        provider_key_id: "original",
        provider_state_version: 1,
        issued_at: "issued",
        expires_at: "expires",
        grant_fingerprint: "scope",
    };
    assert!(delivery_material_matches(true, authority, authority));
    assert!(!delivery_material_matches(false, authority, authority));
    assert!(!delivery_material_matches(
        true,
        CredentialAuthorityIdentity {
            provider_state_version: 2,
            ..authority
        },
        authority,
    ));
}

#[test]
fn worker_delivery_uses_the_actual_material_and_admitted_authority() {
    use cma_auth::SecretValue;
    use cma_sandbox_ops::credential_material::CredentialMaterial;
    use cma_sandbox_ops::worker::credential_delivery_policy::material_matches;

    let (sandbox, _) = super::runtime_authority_fixture();
    let admitted = sandbox.credential.current.as_ref().unwrap();
    let mut material = CredentialMaterial {
        source: sandbox.credential.source.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        authority: admitted.clone(),
        value: SecretValue::new("fixture".into()),
        github_route: None,
    };
    assert!(material_matches(&sandbox, admitted, &material));
    let mut different = admitted.clone();
    different.provider_state_version += 1;
    assert!(!material_matches(&sandbox, &different, &material));
    material.owner = layer2_core::SubjectId::new("foreign");
    assert!(!material_matches(&sandbox, admitted, &material));
}

#[test]
fn credential_material_preserves_the_exact_connection_and_repository() {
    use cma_auth::SecretValue;
    use cma_sandbox_ops::credential_material::CredentialMaterial;
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
        ServiceConnectionSelection,
    };
    use layer2_core::ServiceId;
    use layer3_adapter::{GithubCredentialRoute, GithubRepositoryScope};

    let (mut sandbox, _) = super::runtime_authority_fixture();
    let mut material = CredentialMaterial {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        source: sandbox.credential.source.clone(),
        authority: sandbox.credential.current.clone().unwrap(),
        value: SecretValue::new("fixture".into()),
        github_route: None,
    };
    assert!(material.matches_connection(&sandbox));
    let route = GithubCredentialRoute {
        service_id: "connection".into(),
        catalog_id: "catalog".into(),
        other_services: vec![],
        repository_scope: Some(GithubRepositoryScope {
            repository: "owner/repo".into(),
            required_scope: GithubRepositoryScopeNeed::PublicRepo,
            manage_url: "https://example.test/keys/connection".into(),
        }),
    };
    material.github_route = Some(route.clone());
    assert!(!material.matches_connection(&sandbox));
    sandbox.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new("api-github"),
                connection_id: "connection".into(),
            },
            requirement: RepositoryCredentialRequirement::PublicRepositoryWrite,
            repository: "owner/repo".into(),
        },
    };
    assert!(material.matches_connection(&sandbox));
    material
        .github_route
        .as_mut()
        .unwrap()
        .repository_scope
        .as_mut()
        .unwrap()
        .required_scope = GithubRepositoryScopeNeed::Repo;
    assert!(!material.matches_connection(&sandbox));
    let mut bad_route = route.clone();
    bad_route.repository_scope.as_mut().unwrap().manage_url =
        "https://example.test/keys/other".into();
    material.github_route = Some(bad_route);
    assert!(!material.matches_connection(&sandbox));
    let mut foreign_route = route;
    foreign_route.service_id = "other".into();
    foreign_route.repository_scope.as_mut().unwrap().manage_url =
        "https://example.test/keys/other".into();
    material.github_route = Some(foreign_route);
    assert!(!material.matches_connection(&sandbox));
    material.github_route = None;
    assert!(!material.matches_connection(&sandbox));
}

#[test]
fn material_digest_matches_rule() {
    assert!(material_digest_matches("provided-same", "provided-same"));
    assert!(!material_digest_matches("provided-same", "provided-other"));
    assert!(!material_digest_matches("provided-same", "same"));
}

#[test]
fn material_owner_rule() {
    let managed = MaterialOwner {
        sandbox: "s",
        owner: "owner",
        source: CredentialSourceIdentity::Managed,
    };
    assert!(material_owner(managed, managed));
    assert!(!material_owner(
        MaterialOwner {
            owner: "foreign",
            ..managed
        },
        managed
    ));
    assert!(!material_owner(
        MaterialOwner {
            source: CredentialSourceIdentity::Provided { digest: "fixture" },
            ..managed
        },
        managed
    ));
    assert!(!material_owner(
        MaterialOwner {
            sandbox: "foreign",
            ..managed
        },
        managed
    ));
}

#[test]
fn image_credential_matches_exact_custody() {
    let authority = CredentialAuthorityIdentity {
        generation: 5,
        provider_key_id: "provider-key",
        provider_state_version: 7,
        issued_at: "now",
        expires_at: "later",
        grant_fingerprint: "current-grants",
    };
    let source = CredentialSourceIdentity::Binding {
        id: "binding",
        endpoint: Some("https://tools.example"),
    };
    let admitted = ImageCredentialIdentity {
        sandbox: "sandbox",
        owner: "owner",
        source,
        authority,
    };
    assert!(image_credential_identity_matches(admitted, admitted));
    for observed in [
        ImageCredentialIdentity {
            sandbox: "foreign",
            ..admitted
        },
        ImageCredentialIdentity {
            owner: "foreign",
            ..admitted
        },
        ImageCredentialIdentity {
            source: CredentialSourceIdentity::Binding {
                id: "binding",
                endpoint: None,
            },
            ..admitted
        },
        ImageCredentialIdentity {
            source: CredentialSourceIdentity::Binding {
                id: "binding",
                endpoint: Some("https://different.example"),
            },
            ..admitted
        },
        ImageCredentialIdentity {
            source: CredentialSourceIdentity::Provided { digest: "binding" },
            ..admitted
        },
        ImageCredentialIdentity {
            authority: CredentialAuthorityIdentity {
                provider_state_version: 8,
                ..authority
            },
            ..admitted
        },
        ImageCredentialIdentity {
            authority: CredentialAuthorityIdentity {
                grant_fingerprint: "previous-grants",
                ..authority
            },
            ..admitted
        },
    ] {
        assert!(!image_credential_identity_matches(observed, admitted));
    }

    let connected = ImageCredentialIdentity {
        source: CredentialSourceIdentity::ManagedConnection {
            service: "api-github",
            connection: "connection",
            repository: "owner/repo",
            public_repository: true,
        },
        ..admitted
    };
    assert!(image_credential_identity_matches(connected, connected));
    let private = ImageCredentialIdentity {
        source: CredentialSourceIdentity::ManagedConnection {
            service: "api-github",
            connection: "connection",
            repository: "owner/repo",
            public_repository: false,
        },
        ..connected
    };
    assert!(!image_credential_identity_matches(private, connected));
}

#[test]
fn create_credential_uses_exact_custody_or_first_mint() {
    use std::cell::Cell;
    use std::future::ready;

    use cma_operation_runner::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use cma_sandbox_domain::lease::ActiveOpLease;
    use cma_sandbox_ops::credential_create::issue_for_create;
    use cma_sandbox_ops::credential_material::CredentialError;
    use layer2_core::{sandbox::{Sandbox, SandboxCredentialSource}, SandboxId};

    let (mut sandbox, _) = super::runtime_authority_fixture();
    let mut operation = OperationContext {
        sandbox_id: SandboxId("foreign".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "create".into(),
            MajorOpKind::ProvisionSandbox,
            "member".into(),
            1,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture".into(),
            claim: None,
            controller: None,
        },
    };
    let read = Cell::new(None);
    let mint = Cell::new(None);
    let read_material = |generation| {
        assert_eq!(read.replace(Some(generation)), None);
        ready(Ok(None))
    };
    let issue = |generation| {
        assert_eq!(mint.replace(Some(generation)), None);
        ready(Err(CredentialError::Unavailable("fixture mint".into())))
    };
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let run = |sandbox: &Sandbox, operation: &OperationContext| {
        runtime.block_on(issue_for_create(sandbox, operation, read_material, issue))
    };
    assert!(matches!(
        run(&sandbox, &operation),
        Err(CredentialError::Security(detail)) if detail == "credential issuance does not match the admitted create"
    ));
    assert_eq!((read.get(), mint.get()), (None, None));

    operation.sandbox_id = sandbox.id.clone();
    assert!(matches!(run(&sandbox, &operation), Err(CredentialError::Uncertain)));
    assert_eq!((read.get(), mint.get()), (None, None));

    sandbox.credential.delivered = false;
    sandbox.credential.current = None;
    sandbox.credential.key_generation = 0;
    assert!(sandbox.validate().is_ok());
    assert!(matches!(
        run(&sandbox, &operation),
        Err(CredentialError::Unavailable(detail)) if detail == "fixture mint"
    ));
    assert_eq!((read.get(), mint.take()), (None, Some(1)));

    sandbox.credential.source = SandboxCredentialSource::Provided { key_sha256: "a".repeat(64) };
    sandbox.credential.key_generation = 9;
    assert!(sandbox.validate().is_ok());
    assert!(matches!(run(&sandbox, &operation), Err(CredentialError::Uncertain)));
    assert_eq!((read.get(), mint.get()), (Some(9), None));
}

#[test]
fn unavailable_credentials_refuse_and_return_no_material() {
    use cma_sandbox_ops::credential_material::CredentialError;
    use cma_sandbox_ops::unavailable_credentials::UnavailableSandboxCredentials;

    let credentials = UnavailableSandboxCredentials;
    assert!(matches!(
        credentials.refuse::<()>(),
        Err(CredentialError::Security(detail)) if detail == "sandbox credentials require provider authentication authority"
    ));
    assert!(matches!(credentials.read_material(), Ok(None)));
}

#[test]
fn replayed_material_preserves_custody_and_exact_lease() {
    use std::time::{Duration, SystemTime};

    use cma_auth::SecretValue;
    use cma_sandbox_domain::lease::ActiveOpLease;
    use cma_sandbox_ops::credential_fingerprint::{admitted, replay_material};
    use cma_sandbox_ops::credential_material::{CredentialError, CredentialMaterial};
    use layer2_core::SubjectId;

    let (sandbox, _) = super::runtime_authority_fixture();
    let lease = ActiveOpLease::successor(
        None,
        "replay".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    assert_eq!(lease.originating_fence(), 1);
    let intent = CredentialIssuance {
        operation_id: "replay".into(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "fixture-provider".into(),
            request_digest: "fixture-digest".into(),
        },
        owner_authority: None,
        original_holder: "member".into(),
        original_fence: 1,
        created_at: "2026-09-05T00:00:00Z".into(),
        next_check_at: "2026-09-05T00:00:00Z".into(),
        state: IssuanceState::Accepted,
    };
    let mut material = CredentialMaterial {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        source: sandbox.credential.source.clone(),
        authority: sandbox.credential.current.clone().unwrap(),
        value: SecretValue::new("replay-fixture".into()),
        github_route: None,
    };
    material.authority.grant_fingerprint = admitted(&sandbox.credential.effective_reaches()).unwrap();
    let live = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_566_400);
    let expiry = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_652_800);
    let early = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    let replay = replay_material(material.clone(), &sandbox, Some(&lease), &intent, live).unwrap();
    assert!(replay.matches_mint(&material));
    assert_eq!(replay.value.expose(), "replay-fixture");

    for invalid_clock in [early, expiry] {
        assert!(matches!(
            replay_material(material.clone(), &sandbox, Some(&lease), &intent, invalid_clock),
            Err(CredentialError::Uncertain)
        ));
    }
    let mut foreign = material.clone();
    foreign.owner = SubjectId("other-owner".into());
    assert!(matches!(
        replay_material(foreign, &sandbox, Some(&lease), &intent, early),
        Err(CredentialError::Security(detail)) if detail == "credential custody crossed its owner boundary"
    ));
    let mut wrong_intent = intent.clone();
    wrong_intent.original_fence = 2;
    assert!(matches!(
        replay_material(material.clone(), &sandbox, Some(&lease), &wrong_intent, live),
        Err(CredentialError::Uncertain)
    ));
    material.authority.grant_fingerprint = "previous-grant".into();
    assert!(matches!(
        replay_material(material.clone(), &sandbox, Some(&lease), &intent, live),
        Err(CredentialError::Uncertain)
    ));
    assert!(replay_material(material, &sandbox, None, &intent, early).is_ok());
}

#[test]
fn replayed_material_rule() {
    let prepared = IssuanceIdentity::Prepared {
        provider_identity: "issuer".into(),
        request_digest: "digest".into(),
    };
    assert!(replayed_material(
        &prepared,
        7,
        7,
        2,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        7,
        7,
        2,
        2,
        "at",
        "at",
        Some(50),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        8,
        7,
        2,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        7,
        7,
        2,
        2,
        "other",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &IssuanceIdentity::LegacyUnobserved,
        7,
        7,
        2,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        7,
        7,
        3,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared, 7, 7, 2, 2, "at", "at", None, 50
    ));
}

#[test]
fn issuance_identity_keeps_durable_wire_forms() {
    let prepared = IssuanceIdentity::Prepared {
        provider_identity: "issuer".into(),
        request_digest: "digest".into(),
    };
    let prepared_wire = serde_json::json!({
        "kind": "prepared",
        "provider_identity": "issuer",
        "request_digest": "digest",
    });
    let legacy_wire = serde_json::json!({"kind": "legacy_unobserved"});
    assert_eq!(serde_json::to_value(&prepared).unwrap(), prepared_wire);
    assert_eq!(
        serde_json::from_value::<IssuanceIdentity>(prepared_wire).unwrap(),
        prepared
    );
    assert_eq!(
        serde_json::to_value(&IssuanceIdentity::LegacyUnobserved).unwrap(),
        legacy_wire
    );
    assert_eq!(
        serde_json::from_value::<IssuanceIdentity>(legacy_wire).unwrap(),
        IssuanceIdentity::LegacyUnobserved
    );
    assert!(
        serde_json::from_value::<IssuanceIdentity>(serde_json::json!({
            "kind": "prepared",
            "provider_identity": "issuer",
            "request_digest": "digest",
            "unrecognized": true,
        }))
        .is_err()
    );
}

#[test]
fn issuer_retryable_status_rule() {
    assert!(issuer_retryable_status(429));
    assert!(issuer_retryable_status(500));
    assert!(issuer_retryable_status(503));
    assert!(!issuer_retryable_status(499));
    assert!(!issuer_retryable_status(401));
}

#[test]
fn legacy_retirement_scope_rule() {
    assert!(legacy_retirement_scope(None, Some(7)));
    assert!(!legacy_retirement_scope(None, None));
    assert!(!legacy_retirement_scope(Some(6), Some(7)));
}

#[test]
fn retirement_observation_current_rule() {
    let scope = [1; 32];
    let mut other = scope;
    other[31] = 2;
    assert!(retirement_observation_current(
        &scope,
        &scope,
        Some(7),
        Some(7)
    ));
    assert!(retirement_observation_current(&scope, &scope, None, None));
    assert!(!retirement_observation_current(
        &scope,
        &scope,
        None,
        Some(7)
    ));
    assert!(!retirement_observation_current(
        &scope,
        &scope,
        Some(6),
        Some(7)
    ));
    assert!(!retirement_observation_current(
        &scope,
        &other,
        Some(8),
        Some(7)
    ));
}

#[test]
fn same_owner_scope_rule() {
    let scope = [1; 32];
    let mut other = scope;
    other[31] = 2;
    assert!(same_owner_scope(&scope, &scope));
    assert!(!same_owner_scope(&scope, &other));
}

#[test]
fn retirement_verdict_rule() {
    use RetirementVerdict::*;
    let current = RetirementVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 11,
        token_generation: Some(7),
    };
    let consent = [3; 32];
    let legacy = RetirementVersion {
        scope: consent,
        token_generation: None,
        ..current
    };
    let newer = RetirementVersion {
        granted_at_ms: 12,
        ..current
    };
    assert_eq!(
        retirement_verdict(Some(legacy), Some(current), Some((current, consent))),
        Admitted
    );
    assert_eq!(
        retirement_verdict(Some(legacy), Some(current), Some((newer, consent))),
        CheckReplacement {
            observed: newer,
            renewal: RetirementRenewal {
                previous: newer,
                missing: false
            },
        }
    );
    assert_eq!(
        retirement_verdict(Some(current), Some(current), Some((newer, consent))),
        CheckReplacement {
            observed: newer,
            renewal: RetirementRenewal {
                previous: current,
                missing: false
            },
        }
    );
    assert_eq!(
        retirement_verdict(Some(legacy), Some(current), None),
        Renew(RetirementRenewal {
            previous: current,
            missing: true
        })
    );
    assert_eq!(retirement_verdict(None, Some(current), None), Unverified);
    let foreign = RetirementVersion {
        scope: consent,
        ..current
    };
    assert_eq!(
        retirement_verdict(Some(foreign), Some(current), Some((newer, consent))),
        Unverified
    );
    let stale = RetirementVersion {
        token_generation: Some(6),
        ..current
    };
    assert_eq!(
        retirement_verdict(Some(newer), Some(current), Some((stale, consent))),
        Renew(RetirementRenewal {
            previous: newer,
            missing: false
        })
    );
}

#[test]
fn retirement_authority_matches_rule() {
    let current = RetirementVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 11,
        token_generation: Some(7),
    };
    let mut altered_grant = current;
    altered_grant.grant[15] = 4;
    assert!(retirement_authority_matches(current, current, None));
    assert!(!retirement_authority_matches(current, altered_grant, None));
    assert!(!retirement_authority_matches(
        current,
        RetirementVersion {
            granted_at_ms: 12,
            ..current
        },
        None,
    ));
    let historical = RetirementVersion {
        scope: [3; 32],
        token_generation: None,
        ..current
    };
    assert!(!retirement_authority_matches(historical, current, None));
    assert!(retirement_authority_matches(
        historical,
        current,
        Some(&historical.scope)
    ));
    assert!(!retirement_authority_matches(
        historical,
        current,
        Some(&current.scope)
    ));
}

#[test]
fn retirement_replacement_rule() {
    let previous = RetirementVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 11,
        token_generation: Some(7),
    };
    let observed = RetirementVersion {
        granted_at_ms: 12,
        ..previous
    };
    let renewal = RetirementRenewal {
        previous,
        missing: false,
    };
    assert_eq!(
        retirement_replacement(Some(()), observed, renewal),
        Ok(observed)
    );
    assert_eq!(
        retirement_replacement(None::<()>, observed, renewal),
        Err(renewal)
    );
}

#[test]
fn retirement_issuance_rule() {
    let exact = IssuanceIdentity::Prepared {
        provider_identity: "provider".into(),
        request_digest: "fixture".into(),
    };
    let classify = |recorded, identity, state, provider| {
        retirement_issuance(recorded, ("s", "owner"), identity, state, provider)
    };
    assert_eq!(
        classify(
            ("s", "owner", 8),
            &exact,
            IssuanceState::Accepted,
            "provider"
        ),
        RetirementIssuance::ReadMaterial(8)
    );
    assert_eq!(
        classify(
            ("s", "owner", 8),
            &exact,
            IssuanceState::Unknown,
            "provider"
        ),
        RetirementIssuance::NoAuthority
    );
    assert_eq!(
        classify(("s", "owner", 8), &exact, IssuanceState::Unknown, "other"),
        RetirementIssuance::WrongProvider
    );
    assert_eq!(
        classify(("s", "other", 8), &exact, IssuanceState::Unknown, "other"),
        RetirementIssuance::Foreign
    );
    assert_eq!(
        classify(
            ("s", "owner", 8),
            &IssuanceIdentity::LegacyUnobserved,
            IssuanceState::Accepted,
            "provider"
        ),
        RetirementIssuance::NoAuthority
    );
}

#[test]
fn retirement_key_matches_rule() {
    assert!(retirement_key_matches(("key", 7), "key", Some(7)));
    assert!(!retirement_key_matches(("key", 6), "key", Some(7)));
    assert!(retirement_key_matches(("key", 6), "key", None));
    assert!(!retirement_key_matches(("other", 7), "key", None));
}

#[test]
fn retirement_recorded_key_rule() {
    assert!(retirement_recorded_key(Some("key"), None, &[], "key"));
    assert!(retirement_recorded_key(None, Some("key"), &[], "key"));
    assert!(retirement_recorded_key(
        None,
        None,
        &["other", "key"],
        "key"
    ));
    assert!(!retirement_recorded_key(
        None,
        None,
        &["other", "key-extra"],
        "key"
    ));
}

#[test]
fn retirement_debt_rule() {
    assert_eq!(
        retirement_debt(("s", "owner", "key"), ("s", "owner", "key")),
        Some(true)
    );
    assert_eq!(
        retirement_debt(("s", "owner", "other"), ("s", "owner", "key")),
        Some(false)
    );
    assert_eq!(
        retirement_debt(("s", "other", "key"), ("s", "owner", "key")),
        None
    );
    assert_eq!(
        retirement_debt(("other", "owner", "key"), ("s", "owner", "key")),
        None
    );
}

fn retirement_versions() -> (RetirementVersion, RetirementVersion) {
    let current = RetirementVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 11,
        token_generation: Some(7),
    };
    let historical = RetirementVersion {
        grant: [9; 16],
        granted_at_ms: 4,
        token_generation: None,
        ..current
    };
    (historical, current)
}

#[test]
fn retirement_baseline_rule() {
    let (historical, current) = retirement_versions();
    assert_eq!(
        retirement_baseline(Some(historical), None),
        Some(historical)
    );
    assert_eq!(
        retirement_baseline(Some(historical), Some(current)),
        Some(RetirementVersion {
            granted_at_ms: 4,
            ..current
        })
    );
    let mut foreign = historical;
    foreign.scope[31] = 8;
    assert_eq!(
        retirement_baseline(Some(foreign), Some(current)),
        Some(current)
    );
}

#[test]
fn retirement_missing_token_rule() {
    let (historical, current) = retirement_versions();
    assert_eq!(
        retirement_missing_token(Some(historical), Some(current)),
        Some(current)
    );
    assert_eq!(
        retirement_missing_token(Some(current), Some(historical)),
        Some(current)
    );
    assert_eq!(retirement_missing_token(None, Some(current)), Some(current));
    assert_eq!(retirement_missing_token(Some(current), None), None);
}

#[test]
fn retirement_unadmitted_scope_rule() {
    let (historical, current) = retirement_versions();
    assert!(retirement_unadmitted_scope(Some(historical), current));
    assert!(!retirement_unadmitted_scope(None, current));
    let mut foreign = historical;
    foreign.scope[31] = 8;
    assert!(!retirement_unadmitted_scope(Some(foreign), current));
}

#[test]
fn retirement_refusal_authority_rule() {
    let (historical, current) = retirement_versions();
    assert_eq!(
        retirement_refusal_authority(Some(historical), current),
        Some(historical)
    );
    assert_eq!(retirement_refusal_authority(None, historical), None);
    let mut foreign = historical;
    foreign.scope[31] = 8;
    assert_eq!(
        retirement_refusal_authority(Some(foreign), current),
        Some(current)
    );
}

#[test]
fn retirement_admission_preserves_the_layer2_replacement_and_renewal() {
    use cma_sandbox_ops::credential_material::{
        verify_retirement_admission, CredentialError, RetirementAuthorityObservation,
    };
    use layer2_core::sandbox::{RetirementAuthorityVersion, RetirementCredentialRecovery};

    let baseline = RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 11,
        token_generation: Some(7),
    };
    let consent = [3; 32];
    let admitted = RetirementAuthorityVersion {
        scope: consent,
        token_generation: None,
        ..baseline
    };
    let recovery = RetirementCredentialRecovery {
        newer_than_ms: 0,
        expected_scope: admitted.scope,
        previous_token_generation: None,
        authorization_updated: false,
        admitted: Some(admitted),
    };
    let observe = |version| {
        Some(RetirementAuthorityObservation {
            version,
            consent_scope: consent,
        })
    };
    assert_eq!(
        verify_retirement_admission(recovery, Some(baseline), observe(baseline)),
        Ok(())
    );
    let newer = RetirementAuthorityVersion {
        granted_at_ms: 12,
        ..baseline
    };
    assert_eq!(
        verify_retirement_admission(recovery, Some(baseline), observe(newer)),
        Err(CredentialError::RetirementAuthorityReplaced(newer))
    );
    let mut changed = baseline;
    changed.grant[15] = 4;
    assert_eq!(
        verify_retirement_admission(recovery, Some(baseline), observe(changed)),
        Err(CredentialError::OwnerReauthorization {
            previous: changed,
            missing: false
        })
    );
    assert_eq!(
        verify_retirement_admission(recovery, Some(baseline), None),
        Err(CredentialError::OwnerReauthorization {
            previous: baseline,
            missing: true
        })
    );
}

#[test]
fn issuance_resume_rule() {
    use IssuanceResume::*;
    use IssuanceState::{Accepted, Unknown};

    let identity = |owner, sandbox, operation, generation| IssuanceResumeIdentity {
        owner,
        sandbox,
        operation,
        generation,
    };
    let requested = |generation| identity("owner", "sbx_a", "operation", generation);
    assert_eq!(
        issuance_resume(
            identity("other", "sbx_a", "operation", 7),
            requested(7),
            Unknown,
            false,
            6
        ),
        Foreign
    );
    assert_eq!(
        issuance_resume(
            identity("owner", "sbx_b", "operation", 7),
            requested(7),
            Accepted,
            true,
            6
        ),
        Foreign
    );
    assert_eq!(
        issuance_resume(requested(7), requested(7), Unknown, false, 6),
        Observe
    );
    assert_eq!(
        issuance_resume(requested(7), requested(7), Unknown, true, 7),
        Uncertain
    );
    assert_eq!(
        issuance_resume(
            identity("owner", "sbx_a", "other", 7),
            requested(7),
            Accepted,
            true,
            6
        ),
        Uncertain
    );
    assert_eq!(
        issuance_resume(requested(7), requested(7), Accepted, true, 6),
        Replay
    );
    assert_eq!(
        issuance_resume(requested(7), requested(8), Accepted, true, 6),
        Uncertain
    );
    assert_eq!(
        issuance_resume(requested(7), requested(8), Accepted, true, 7),
        New
    );
    assert_eq!(
        issuance_resume(requested(7), requested(8), Unknown, true, 7),
        New
    );
}

#[test]
fn issuance_record_resumes_under_its_original_custody() {
    use cma_sandbox_ops::credential_material::resume_credential_issuance;
    use IssuanceResume::*;

    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.credential.key_generation = 6;
    let mut record = CredentialIssuance {
        operation_id: "original-operation".into(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: 7,
        identity: IssuanceIdentity::LegacyUnobserved,
        owner_authority: None,
        original_holder: "member".into(),
        original_fence: 12,
        created_at: "2026-12-31T02:00:00Z".into(),
        next_check_at: "2026-12-31T02:00:30Z".into(),
        state: IssuanceState::Accepted,
    };
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original-operation", 7, true),
        Replay
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "other-operation", 7, true),
        Uncertain
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "next-operation", 8, true),
        Uncertain
    );
    sandbox.credential.key_generation = 7;
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "next-operation", 8, true),
        New
    );
    record.state = IssuanceState::Unknown;
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original-operation", 7, false),
        Observe
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original-operation", 7, true),
        Uncertain
    );
    let mut foreign = record.clone();
    foreign.owner = layer2_core::SubjectId::new("foreign-owner");
    assert_eq!(
        resume_credential_issuance(&foreign, &sandbox, "original-operation", 7, true),
        Foreign
    );
    record.sandbox_id = layer2_core::SandboxId("sbx_foreign".into());
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original-operation", 7, true),
        Foreign
    );
}

#[test]
fn issuance_record_keeps_durable_wire_forms() {
    let legacy = serde_json::json!({
        "operation_id": "operation",
        "sandbox_id": "sbx_a",
        "owner": "owner",
        "generation": 7,
        "identity": {"kind": "legacy_unobserved"},
        "original_holder": "member",
        "original_fence": 12,
        "created_at": "2026-12-31T02:00:00Z",
        "next_check_at": "2026-12-31T02:00:30Z",
        "state": "unknown",
    });
    let record = serde_json::from_value::<CredentialIssuance>(legacy.clone()).unwrap();
    assert_eq!(record.state, IssuanceState::Unknown);
    assert!(record.owner_authority.is_none());
    assert_eq!(serde_json::to_value(record).unwrap(), legacy);

    let mut prepared = legacy;
    prepared["identity"] = serde_json::json!({
        "kind": "prepared",
        "provider_identity": "issuer",
        "request_digest": "digest",
    });
    prepared["owner_authority"] = serde_json::json!({
        "grant": ([4_u8; 16]),
        "scope": ([5_u8; 32]),
        "granted_at_ms": 100,
        "token_generation": 2,
    });
    prepared["state"] = serde_json::json!("accepted");
    let record = serde_json::from_value::<CredentialIssuance>(prepared.clone()).unwrap();
    assert_eq!(record.state, IssuanceState::Accepted);
    assert_eq!(serde_json::to_value(record).unwrap(), prepared);

    prepared["unknown_field"] = serde_json::json!(true);
    assert!(serde_json::from_value::<CredentialIssuance>(prepared).is_err());
}

#[test]
fn issuance_resume_reads_the_retained_record_and_live_sandbox() {
    use cma_sandbox_ops::credential_material::resume_credential_issuance;
    use IssuanceResume::{Foreign, New, Observe, Replay, Uncertain};

    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.credential.key_generation = 6;
    let mut record = CredentialIssuance {
        operation_id: "original".into(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: 7,
        identity: IssuanceIdentity::LegacyUnobserved,
        owner_authority: None,
        original_holder: "holder".into(),
        original_fence: 12,
        created_at: "2026-12-31T02:00:00Z".into(),
        next_check_at: "2026-12-31T02:00:30Z".into(),
        state: IssuanceState::Unknown,
    };
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original", 7, true),
        Uncertain
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original", 7, false),
        Observe
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "successor", 8, true),
        Uncertain
    );

    record.state = IssuanceState::Accepted;
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "original", 7, true),
        Replay
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "foreign", 7, true),
        Uncertain
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "foreign", 7, false),
        Replay
    );
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "successor", 8, true),
        Uncertain
    );
    sandbox.credential.key_generation = record.generation;
    assert_eq!(
        resume_credential_issuance(&record, &sandbox, "successor", 8, true),
        New
    );

    let mut foreign = record.clone();
    foreign.sandbox_id.0.push_str("-other");
    assert_eq!(
        resume_credential_issuance(&foreign, &sandbox, "original", 7, true),
        Foreign
    );
    foreign.sandbox_id = record.sandbox_id.clone();
    foreign.owner.0.push_str("-other");
    assert_eq!(
        resume_credential_issuance(&foreign, &sandbox, "original", 7, true),
        Foreign
    );
}

#[test]
fn issuance_scope_current_rule() {
    let scope = [1; 32];
    let mut other = scope;
    other[31] = 2;
    assert!(issuance_scope_current(8, 7, &scope, &scope));
    assert!(!issuance_scope_current(7, 7, &scope, &scope));
    assert!(!issuance_scope_current(8, 7, &scope, &other));
}

#[test]
fn issuance_operation_allowed_rule() {
    use CredentialIssuanceOperation::{Create, Revive};
    use MajorOpKind::{ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};

    assert!(issuance_operation_allowed(
        "s",
        "s",
        Create,
        ClaimPreparedSandbox,
        Executing
    ));
    assert!(!issuance_operation_allowed(
        "foreign",
        "s",
        Create,
        ClaimPreparedSandbox,
        Executing,
    ));
    assert!(!issuance_operation_allowed(
        "s",
        "s",
        Create,
        PauseSandbox,
        Executing
    ));
    assert!(!issuance_operation_allowed(
        "s",
        "s",
        Create,
        ClaimPreparedSandbox,
        FencingRollback,
    ));

    for (request, kind, expected) in [
        (Create, ProvisionSandbox, true),
        (Revive, ReviveSandbox, true),
        (Revive, ClaimPreparedSandbox, false),
        (Revive, ProvisionSandbox, false),
        (Create, ReviveSandbox, false),
        (Revive, PauseSandbox, false),
    ] {
        assert_eq!(
            issuance_operation_allowed("s", "s", request, kind, Executing),
            expected,
            "{request:?} from {kind:?}"
        );
        assert!(!issuance_operation_allowed(
            "foreign", "s", request, kind, Executing
        ));
        assert!(!issuance_operation_allowed(
            "s",
            "s",
            request,
            kind,
            FencingRollback
        ));
    }
}

#[test]
fn issuance_generation_allowed_rule() {
    assert!(issuance_generation_allowed(None, 3, 4));
    assert!(!issuance_generation_allowed(Some(4), 3, 4));
    assert!(!issuance_generation_allowed(None, 4, 4));
    assert!(!issuance_generation_allowed(None, u64::MAX, 4));
    assert!(issuance_generation_allowed(None, u64::MAX - 1, u64::MAX));
    assert!(!issuance_generation_allowed(None, u64::MAX, 0));
}

#[test]
fn mint_write_disposition_rule() {
    use MintWriteDisposition::{Refused, Uncertain, Written};

    assert_eq!(mint_write_disposition(&Ok::<_, &str>(true)), Written);
    assert_eq!(mint_write_disposition(&Ok::<_, &str>(false)), Refused);
    assert_eq!(
        mint_write_disposition(&Err("store response lost")),
        Uncertain
    );
}

#[test]
fn mint_result_matches_rule() {
    let alternatives = [];
    let admitted = || MintMaterialIdentity {
        owner: "owner",
        source: CredentialSourceIdentity::Managed,
        authority: CredentialAuthorityIdentity {
            generation: 3,
            provider_key_id: "provider",
            provider_state_version: 2,
            issued_at: "created",
            expires_at: "expires",
            grant_fingerprint: "grant",
        },
        route: Some(MintRouteIdentity {
            service: "github",
            catalog: "catalog",
            alternatives: &alternatives,
            repository: None,
        }),
        value: "fixture-value",
    };
    assert!(mint_result_matches(admitted(), admitted()));
    assert!(!mint_result_matches(
        MintMaterialIdentity {
            owner: "foreign",
            ..admitted()
        },
        admitted(),
    ));
    let mut changed = admitted();
    changed.authority.generation = 4;
    assert!(!mint_result_matches(changed, admitted()));
    assert!(!mint_result_matches(
        MintMaterialIdentity {
            route: None,
            ..admitted()
        },
        admitted(),
    ));
    assert!(!mint_result_matches(
        MintMaterialIdentity {
            value: "other-value",
            ..admitted()
        },
        admitted(),
    ));
    assert!(!mint_result_matches(
        MintMaterialIdentity {
            source: CredentialSourceIdentity::Provided { digest: "supplied" },
            ..admitted()
        },
        admitted(),
    ));
}

#[test]
fn mint_readback_compares_the_stored_records() {
    use cma_auth::SecretValue;
    use cma_sandbox_ops::credential_material::CredentialMaterial;
    use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxCredentialSource};
    use layer2_core::{SandboxId, SubjectId};
    use layer3_adapter::{GithubCredentialRoute, GithubRepositoryScope};

    let recorded = CredentialMaterial {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        source: SandboxCredentialSource::Binding {
            binding_id: "connection".into(),
            tool_endpoint: None,
        },
        authority: SandboxCredentialAuthority {
            generation: 3,
            provider_key_id: "provider".into(),
            provider_state_version: 2,
            issued_at: "created".into(),
            expires_at: "expires".into(),
            grant_fingerprint: "grant".into(),
        },
        github_route: Some(GithubCredentialRoute {
            service_id: "api-github".into(),
            catalog_id: "catalog".into(),
            other_services: vec![PlatformServiceRoute {
                service_id: "api-secondary".into(),
                slug: "secondary".into(),
                catalog_id: None,
            }],
            repository_scope: Some(GithubRepositoryScope {
                repository: "owner/repository".into(),
                required_scope: GithubRepositoryScopeNeed::Repo,
                manage_url: "https://example.test/manage".into(),
            }),
        }),
        value: SecretValue::new("fixture-minted-value".into()),
    };
    assert!(recorded.matches_mint(&recorded.clone()));
    let mut changed = recorded.clone();
    changed.github_route.as_mut().unwrap().other_services[0].catalog_id = Some(String::new());
    assert!(!recorded.matches_mint(&changed));
    let mut changed = recorded.clone();
    changed
        .github_route
        .as_mut()
        .unwrap()
        .repository_scope
        .as_mut()
        .unwrap()
        .manage_url = "https://example.test/other".into();
    assert!(!recorded.matches_mint(&changed));
    let mut changed = recorded.clone();
    changed.source = SandboxCredentialSource::Binding {
        binding_id: "connection".into(),
        tool_endpoint: Some(String::new()),
    };
    assert!(!recorded.matches_mint(&changed));
    let mut changed = recorded.clone();
    changed.authority.grant_fingerprint = "other".into();
    assert!(!recorded.matches_mint(&changed));
    let mut changed = recorded.clone();
    changed.value = SecretValue::new("fixture-other-value".into());
    assert!(!recorded.matches_mint(&changed));
}

#[test]
fn credential_source_identity_matches_rule() {
    use CredentialSourceIdentity::{Binding, Managed, ManagedConnection, Provided};

    assert!(credential_source_identity_matches(Managed, Managed));
    assert!(!credential_source_identity_matches(
        Managed,
        Provided { digest: "one" }
    ));
    assert!(!credential_source_identity_matches(
        Provided { digest: "one" },
        Provided { digest: "two" },
    ));
    assert!(!credential_source_identity_matches(
        Binding {
            id: "binding",
            endpoint: Some("first")
        },
        Binding {
            id: "binding",
            endpoint: Some("second")
        },
    ));
    assert!(!credential_source_identity_matches(
        Binding {
            id: "binding",
            endpoint: None
        },
        Binding {
            id: "binding",
            endpoint: Some("")
        },
    ));
    assert!(!credential_source_identity_matches(
        ManagedConnection {
            service: "github",
            connection: "id",
            repository: "one",
            public_repository: true
        },
        ManagedConnection {
            service: "github",
            connection: "id",
            repository: "one",
            public_repository: false
        },
    ));
}

#[test]
fn credential_authority_identity_matches_rule() {
    let admitted = CredentialAuthorityIdentity {
        generation: 3,
        provider_key_id: "provider",
        provider_state_version: 2,
        issued_at: "created",
        expires_at: "expires",
        grant_fingerprint: "grant",
    };
    assert!(credential_authority_identity_matches(admitted, admitted));
    for observed in [
        CredentialAuthorityIdentity {
            generation: 4,
            ..admitted
        },
        CredentialAuthorityIdentity {
            provider_key_id: "other",
            ..admitted
        },
        CredentialAuthorityIdentity {
            provider_state_version: 1,
            ..admitted
        },
        CredentialAuthorityIdentity {
            issued_at: "earlier",
            ..admitted
        },
        CredentialAuthorityIdentity {
            expires_at: "later",
            ..admitted
        },
        CredentialAuthorityIdentity {
            grant_fingerprint: "other",
            ..admitted
        },
    ] {
        assert!(!credential_authority_identity_matches(observed, admitted));
    }
}

#[test]
fn mint_route_identity_matches_rule() {
    let first = PlatformServiceRoute {
        service_id: "first".into(),
        slug: "service-one".into(),
        catalog_id: None,
    };
    let second = PlatformServiceRoute {
        service_id: "second".into(),
        slug: "service-two".into(),
        catalog_id: Some("second-catalog".into()),
    };
    let alternatives = [first.clone(), second.clone()];
    let reversed = [second, first];
    let route = || MintRouteIdentity {
        service: "github",
        catalog: "github-catalog",
        alternatives: &alternatives,
        repository: Some(MintRepositoryIdentity {
            repository: "owner/repository",
            required_scope: GithubRepositoryScopeNeed::Repo,
            manage_url: "https://example.test/manage",
        }),
    };
    assert!(mint_route_identity_matches(None, None));
    assert!(mint_route_identity_matches(Some(route()), Some(route())));
    assert!(!mint_route_identity_matches(
        Some(MintRouteIdentity {
            catalog: "other-catalog",
            ..route()
        }),
        Some(route()),
    ));
    assert!(!mint_route_identity_matches(
        Some(MintRouteIdentity {
            alternatives: &reversed,
            ..route()
        }),
        Some(route()),
    ));
    assert!(!mint_route_identity_matches(
        Some(MintRouteIdentity {
            alternatives: &alternatives[..1],
            ..route()
        }),
        Some(route()),
    ));
    assert!(!mint_route_identity_matches(
        Some(MintRouteIdentity {
            repository: None,
            ..route()
        }),
        Some(route()),
    ));
    let mut wrong_scope = route();
    wrong_scope.repository.as_mut().unwrap().required_scope = GithubRepositoryScopeNeed::PublicRepo;
    assert!(!mint_route_identity_matches(
        Some(wrong_scope),
        Some(route())
    ));
    let mut wrong_url = route();
    wrong_url.repository.as_mut().unwrap().manage_url = "https://example.test/other";
    assert!(!mint_route_identity_matches(Some(wrong_url), Some(route())));
}

#[test]
fn rejected_mint_refusal_rule() {
    use RejectedMintRefusal::*;
    for status in [408, 429, 500, 503, 599] {
        assert_eq!(rejected_mint_refusal(status), Retry);
    }
    for status in [404, 409] {
        assert_eq!(rejected_mint_refusal(status), Inspect);
    }
    for status in [200, 401, 403, 410, 499, 600] {
        assert_eq!(rejected_mint_refusal(status), Stop);
    }
}

#[tokio::test]
async fn mint_reconciliation_keeps_original_custody_and_revocation_order() {
    use cma_auth::auth::keys::{KeyIssuerError, ProviderKeyListingError};
    use cma_auth::SecretValue;
    use cma_sandbox_ops::credential_material::{
        CredentialCustodyError, CredentialError, CredentialMaterial,
    };
    use cma_sandbox_ops::credential_mint_result::reconcile_mint_result;
    use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxCredentialSource};
    use layer2_core::{SandboxId, SubjectId};
    use std::collections::VecDeque;
    use std::future::ready;
    use std::sync::Mutex;

    let intent = CredentialIssuance {
        operation_id: "credential-operation".into(),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        generation: 3,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "identity".into(),
            request_digest: "request".into(),
        },
        owner_authority: None,
        original_holder: "worker".into(),
        original_fence: 9,
        created_at: "2026-01-01T00:00:00Z".into(),
        next_check_at: "2026-01-01T00:01:00Z".into(),
        state: IssuanceState::Unknown,
    };
    let minted = CredentialMaterial {
        sandbox_id: intent.sandbox_id.clone(),
        owner: intent.owner.clone(),
        source: SandboxCredentialSource::Managed,
        authority: SandboxCredentialAuthority {
            generation: 3,
            provider_key_id: "minted-fixture".into(),
            provider_state_version: 2,
            issued_at: intent.created_at.clone(),
            expires_at: "2026-01-01T01:00:00Z".into(),
            grant_fingerprint: "scope".into(),
        },
        value: SecretValue::new("synthetic-mint-value".into()),
        github_route: None,
    };
    let replay = async |write: Result<bool, CredentialCustodyError>,
                        readback: Result<Option<CredentialMaterial>, CredentialError>,
                        retain: Result<(), CredentialCustodyError>,
                        sends: Vec<Result<(), KeyIssuerError>>,
                        listings: Vec<Result<bool, ProviderKeyListingError>>,
                        expected: &[&str]| {
        let calls = Mutex::new(Vec::new());
        let sends = Mutex::new(VecDeque::from(sends));
        let listings = Mutex::new(VecDeque::from(listings));
        let attempt = reconcile_mint_result(
            &intent,
            minted.clone(),
            write,
            async |sandbox, generation| {
                assert_eq!(sandbox.as_str(), "sandbox");
                assert_eq!(generation, 3);
                calls.lock().unwrap().push("read");
                readback
            },
            async |observed_intent, observed_material| {
                assert_eq!(observed_intent, &intent);
                assert!(observed_material.matches_mint(&minted));
                calls.lock().unwrap().push("retain revocation");
                retain
            },
            |id| {
                assert_eq!(id, "minted-fixture");
                calls.lock().unwrap().push("revoke");
                ready(sends.lock().unwrap().pop_front().expect("unexpected revoke"))
            },
            |id| {
                assert_eq!(id, "minted-fixture");
                calls.lock().unwrap().push("inspect");
                ready(listings.lock().unwrap().pop_front().expect("unexpected listing"))
            },
        );
        fn send<T: Send>(future: T) -> T {
            future
        }
        let result = send(attempt).await;
        assert_eq!(*calls.lock().unwrap(), expected);
        assert!(sends.lock().unwrap().is_empty());
        assert!(listings.lock().unwrap().is_empty());
        result
    };

    let material = replay(Ok(true), Ok(None), Ok(()), vec![], vec![], &[])
        .await
        .unwrap();
    assert_eq!(material.authority.provider_key_id, "minted-fixture");

    let write_error = || CredentialCustodyError::Unavailable("no write acknowledgement".into());
    let material = replay(
        Err(write_error()),
        Ok(Some(minted.clone())),
        Ok(()),
        vec![],
        vec![],
        &["read"],
    )
    .await
    .unwrap();
    assert_eq!(material.value.expose(), "synthetic-mint-value");

    let mut mismatched = minted.clone();
    mismatched.authority.generation = 4;
    for (write, readback, retain, expected) in [
        (Ok(false), Ok(Some(mismatched)), Ok(()), &["read"][..]),
        (Err(write_error()), Ok(None), Ok(()), &["read"][..]),
        (
            Ok(false),
            Ok(None),
            Err(CredentialCustodyError::Duplicate),
            &["read", "retain revocation"][..],
        ),
    ] {
        let result = replay(write, readback, retain, vec![], vec![], expected).await;
        assert!(matches!(result, Err(CredentialError::Uncertain)));
    }

    let read_error = CredentialError::Security("custody read refused".into());
    let result = replay(
        Ok(false),
        Err(read_error.clone()),
        Ok(()),
        vec![],
        vec![],
        &["read"],
    )
    .await;
    assert!(matches!(result, Err(error) if error == read_error));

    for (sends, listings, expected) in [
        (
            vec![
                Err(KeyIssuerError::Refused(503)),
                Err(KeyIssuerError::Refused(404)),
            ],
            vec![Ok(false)],
            &["read", "retain revocation", "revoke", "revoke", "inspect"][..],
        ),
        (
            vec![
                Err(KeyIssuerError::Unavailable("provider unavailable".into())),
                Err(KeyIssuerError::Refused(429)),
            ],
            vec![],
            &["read", "retain revocation", "revoke", "revoke"][..],
        ),
        (
            vec![Err(KeyIssuerError::Refused(409))],
            vec![Err(ProviderKeyListingError::TooManyRows { limit: 1 })],
            &["read", "retain revocation", "revoke", "inspect"][..],
        ),
        (
            vec![Err(KeyIssuerError::Refused(409)), Ok(())],
            vec![Ok(true)],
            &["read", "retain revocation", "revoke", "inspect", "revoke"][..],
        ),
    ] {
        let result = replay(Ok(false), Ok(None), Ok(()), sends, listings, expected).await;
        assert!(matches!(result, Err(CredentialError::Uncertain)));
    }
}

#[test]
fn owner_token_scope_uses_the_original_service_and_connection() {
    use cma_sandbox_ops::credential_owner_tokens::{
        issuance_connection_ref, retained_owner_api, retirement_owner_for_baseline, retirement_scope_entry,
        retirement_service_replacement,
    };
    use layer2_core::sandbox::{
        RetirementAuthorityVersion, SandboxServiceScopeRevision, ServiceConnectionSelection,
    };
    use layer2_core::ServiceId;

    assert_eq!(retirement_owner_for_baseline(true, "owner"), Some("owner"));
    assert_eq!(retirement_owner_for_baseline(false, "owner"), None);
    assert!(retained_owner_api(Some(b"owner-api:")));
    assert!(retained_owner_api(Some(b"owner-api:fixture")));
    assert!(!retained_owner_api(Some(b"owner-api")));
    assert!(!retained_owner_api(Some(b"personal:owner-api:fixture")));
    assert!(!retained_owner_api(None));
    assert_eq!(
        retirement_service_replacement("selection", Some(("selection", "connection-id"))),
        Some("connection-id"),
    );
    assert_eq!(
        retirement_service_replacement("secondary", Some(("selection", "connection-id"))),
        None,
    );
    assert_eq!(retirement_scope_entry("é".as_bytes()), (2, "é".as_bytes()));
    assert_eq!(retirement_scope_entry(b""), (0, &b""[..]));

    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 2,
        services: vec![
            ServiceId::new("secondary"),
            ServiceId::new("selection"),
            ServiceId::new("selection"),
        ],
        connection: Some(ServiceConnectionSelection {
            service: ServiceId::new("selection"),
            connection_id: "connection-id".into(),
        }),
        authorized_by: sandbox.owner.clone(),
        authorized_at: "2026-09-05T00:00:00Z".into(),
        credential_generation_floor: 4,
        runtime: sandbox.runtime.clone().unwrap(),
        runtime_services: vec![ServiceId::new("selection")],
    });
    let owner_authority = RetirementAuthorityVersion {
        grant: [1; 16],
        // The old digest frames the ordered distinct set ["connection-id", "secondary"].
        scope: [
            186, 224, 40, 202, 201, 131, 108, 57, 143, 191, 166, 35, 35, 241, 208, 55, 77, 88,
            255, 148, 243, 172, 178, 222, 234, 129, 241, 236, 104, 241, 214, 60,
        ],
        granted_at_ms: 100,
        token_generation: Some(2),
    };
    let mut issuance = CredentialIssuance {
        operation_id: "fixture-issuance".into(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: 5,
        identity: IssuanceIdentity::LegacyUnobserved,
        owner_authority: Some(owner_authority),
        original_holder: "fixture-worker".into(),
        original_fence: 1,
        created_at: "2026-09-05T00:00:00Z".into(),
        next_check_at: "2026-09-05T00:01:00Z".into(),
        state: IssuanceState::Accepted,
    };
    assert_eq!(
        issuance_connection_ref(&sandbox, &issuance).as_deref(),
        Some("connection-id"),
    );
    issuance.generation = 4;
    assert_eq!(issuance_connection_ref(&sandbox, &issuance), None);
    issuance.generation = 5;
    issuance.owner_authority.as_mut().unwrap().scope[31] ^= 1;
    assert_eq!(issuance_connection_ref(&sandbox, &issuance), None);
    issuance.owner_authority = None;
    assert_eq!(issuance_connection_ref(&sandbox, &issuance), None);
}
