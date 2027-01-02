use super::*;

#[tokio::test]
async fn fresh_legacy_issuance_refuses_before_owner_authority_or_provider_requests() {
    let (endpoint, provider, server) = provider().await;
    let custody = Arc::new(MemoryCustody::default());
    let tokens = Arc::new(Tokens::default());
    for _ in 0..2 {
        let controller = ManagedSandboxCredentials::new(
            Arc::new(KeyIssuer::new(reqwest::Client::new(), &endpoint, "test")),
            tokens.clone(),
            custody.clone(),
        );
        let result = controller.issue(&sandbox(), 1, SystemTime::now()).await;
        assert_eq!(
            provider.mints.load(Ordering::SeqCst),
            0,
            "unprotected mint must never dispatch"
        );
        assert_eq!(tokens.calls.load(Ordering::SeqCst), 0);
        assert!(matches!(result, Err(CredentialError::Unavailable(reason))
            if reason == "managed credential issuance requires protected work authority"));
        assert!(custody.values.lock().unwrap().is_empty());
        assert!(custody.intent.lock().unwrap().is_none());
    }
    server.abort();
}

#[tokio::test]
async fn retained_legacy_generation_survives_restart_and_cleanup_without_reminting() {
    let (endpoint, provider, server) = provider().await;
    let custody = Arc::new(MemoryCustody::default());
    let tokens = Arc::new(Tokens::default());
    let original = material(sandbox().owner, "retained-provider-key");
    custody.seed_retained(original.clone()).unwrap();
    for _ in 0..2 {
        let controller = ManagedSandboxCredentials::new(
            Arc::new(KeyIssuer::new(reqwest::Client::new(), &endpoint, "test")),
            tokens.clone(),
            custody.clone(),
        );
        let recovered = controller
            .issue(&sandbox(), 1, SystemTime::now())
            .await
            .unwrap();
        assert_eq!(recovered.authority, original.authority);
        assert_eq!(recovered.value.expose(), original.value.expose());
        assert!(matches!(
            controller.issue(&sandbox(), 2, SystemTime::now()).await,
            Err(CredentialError::Unavailable(_))
        ));
        for wrong_source in [false, true] {
            let mut wrong = sandbox();
            if wrong_source {
                wrong.credential.source = layer2_core::sandbox::SandboxCredentialSource::Provided {
                    key_sha256: "a".repeat(64),
                };
            } else {
                wrong.owner = SubjectId::new("different-owner");
            }
            assert!(matches!(
                controller.issue(&wrong, 1, SystemTime::now()).await,
                Err(CredentialError::Security(_))
            ));
        }
    }
    assert_eq!(tokens.calls.load(Ordering::SeqCst), 0);
    let controller = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), endpoint, "test")),
        tokens,
        custody.clone(),
    );
    assert_eq!(controller.custodied(&sandbox().id).await.unwrap().len(), 1);
    controller
        .revoke(&sandbox(), &original.authority.provider_key_id)
        .await
        .unwrap();
    controller.forget(&sandbox().id, 1).await.unwrap();
    assert!(controller
        .custodied(&sandbox().id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(provider.mints.load(Ordering::SeqCst), 0);
    assert_eq!(*provider.revoked.lock().unwrap(), ["retained-provider-key"]);
    server.abort();
}

#[tokio::test]
async fn retained_revocation_debt_is_retried_before_recovering_legacy_material() {
    let (endpoint, provider, server) = provider().await;
    let custody = Arc::new(MemoryCustody::default());
    let original = material(sandbox().owner, "retained-winner");
    custody.seed_retained(original.clone()).unwrap();
    custody
        .queue_revocation(CredentialRevocation {
            sandbox_id: sandbox().id,
            owner: sandbox().owner,
            provider_key_id: "historical-loser".into(),
        })
        .await
        .unwrap();
    provider.revoke_failures.store(1, Ordering::SeqCst);
    for attempt in 0..2 {
        let controller = ManagedSandboxCredentials::new(
            Arc::new(KeyIssuer::new(reqwest::Client::new(), &endpoint, "test")),
            Arc::new(Tokens::default()),
            custody.clone(),
        );
        let result = controller.issue(&sandbox(), 1, SystemTime::now()).await;
        if attempt == 0 {
            assert!(matches!(result, Err(CredentialError::Unavailable(_))));
            assert_eq!(custody.revocations(&sandbox().id).await.unwrap().len(), 1);
        } else {
            assert_eq!(result.unwrap().authority, original.authority);
            assert!(custody.revocations(&sandbox().id).await.unwrap().is_empty());
        }
    }
    assert_eq!(
        *provider.revoked.lock().unwrap(),
        ["historical-loser", "historical-loser"]
    );
    assert_eq!(provider.mints.load(Ordering::SeqCst), 0);
    server.abort();
}

#[tokio::test]
async fn a_refused_selected_connection_stops_before_scope_preparation_and_dispatch() {
    use crate::auth::{AuthMode, AuthState};
    use crate::trigger::{CmaServiceConnectionBroker, GITHUB_SERVICE};
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
        ServiceConnectionSelection,
    };

    let (endpoint, provider, server) = provider().await;
    let mode = || AuthMode::Trusted {
        subject: "owner".into(),
    };
    let auth = AuthState::in_memory(crate::auth::http_projection::PROJECTION, mode(), None);
    let broker = CmaServiceConnectionBroker::from_auth_config(&mode(), None, auth).unwrap();
    let tokens = Arc::new(Tokens::default());
    let custody = Arc::new(MemoryCustody::default());
    let controller = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), endpoint, "test")),
        tokens.clone(),
        custody.clone(),
    )
    .with_exact_connections(Arc::new(broker));
    let mut row = sandbox();
    let service = ServiceId::new(GITHUB_SERVICE);
    row.credential.reaches = vec![service.clone()];
    row.profile.content.service_scopes = row.credential.reaches.clone();
    row.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: service.clone(),
                connection_id: "provider-github-id".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "fixture/example".into(),
        },
    };

    // The trusted broker always refuses the exact connection. The fixture
    // issuer would accept an ordinary service read if the broker were skipped.
    assert!(matches!(
        protected_issue(&controller, &row, 1).await,
        Err(CredentialError::ServiceNotGranted(actual)) if actual == service
    ));
    assert_eq!(tokens.calls.load(Ordering::SeqCst), 1);
    assert_eq!(provider.service_reads.load(Ordering::SeqCst), 0);
    assert_eq!(provider.mints.load(Ordering::SeqCst), 0);
    assert!(custody.intent.lock().unwrap().is_none());
    server.abort();
}

#[test]
fn pending_key_hashes_service_names_before_connection_substitution() {
    use crate::sandbox::worker::credential_rotation::retained_pending_requires_replacement;
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
        SandboxServiceGrant, ServiceConnectionSelection,
    };

    let mut parent = sandbox();
    let git = ServiceId::new(crate::trigger::GITHUB_SERVICE);
    let model = ServiceId::new("service-a");
    parent.credential.reaches.push(git.clone());
    parent.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: git.clone(),
                connection_id: "exact".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "fixture/private".into(),
        },
    };
    let extra = ServiceId::new("calendar");
    parent.credential.service_grants.push(SandboxServiceGrant {
        services: vec![extra.clone()],
        authorized_by: parent.owner.clone(),
        authorized_at: parent.updated_at.clone(),
        credential_generation_floor: 1,
    });
    let scope = crate::sandbox::credential_key_scope(&parent);
    assert_eq!(scope.services, [git, extra.clone(), model.clone()]);
    assert_eq!(
        scope.consent,
        std::collections::BTreeSet::from([extra, ServiceId::new("exact"), model])
    );
    assert_eq!(
        scope.repository,
        parent.credential.source.initial_connection()
    );
    let mut pending = material(parent.owner.clone(), "pending").authority;
    pending.generation = 2;
    pending.grant_fingerprint = layer2_core::profiles::content_digest(&scope.services).unwrap();
    parent.credential.pending = Some(pending);
    parent.credential.key_generation = 2;
    assert!(!retained_pending_requires_replacement(&parent).unwrap());
    parent.credential.service_grants.clear();
    assert!(retained_pending_requires_replacement(&parent).unwrap());
}

fn primary_route() -> layer3_adapter::GithubCredentialRoute {
    layer3_adapter::GithubCredentialRoute {
        service_id: "git-1".into(),
        catalog_id: "cat-1".into(),
        other_services: vec![],
        repository_scope: None,
    }
}

fn route_step(route: &layer3_adapter::GithubCredentialRoute) -> cma_auth::access_gap::KeyAction {
    use cma_auth::access_gap::{key_access, KeyObservation};
    assert!(route.other_services.is_empty());
    key_access(KeyObservation::Route {
        valid: route.is_valid(),
        attached: route.repository_scope.is_some(),
    })
}

#[test]
fn invalid_primary_service_is_refused_before_attachment() {
    let mut route = primary_route();
    route.service_id.clear();
    assert_eq!(
        route_step(&route),
        cma_auth::access_gap::KeyAction::InvalidRoute
    );
}

#[test]
fn invalid_primary_catalog_is_refused_before_attachment() {
    let mut route = primary_route();
    route.catalog_id.clear();
    assert_eq!(
        route_step(&route),
        cma_auth::access_gap::KeyAction::InvalidRoute
    );
}

#[test]
fn an_attached_repository_for_a_different_connection_is_refused() {
    use cma_auth::access_gap::KeyAction;
    let mut route = primary_route();
    assert_eq!(route_step(&route), KeyAction::Ready);
    route.repository_scope = Some(layer3_adapter::GithubRepositoryScope {
        repository: "owner/repo".into(),
        required_scope: layer3_adapter::GithubRepositoryScopeNeed::Repo,
        manage_url: "https://example.invalid/keys/different".into(),
    });
    assert_eq!(route_step(&route), KeyAction::InvalidRepository);
}

#[test]
fn material_checks_use_the_route_or_the_source_specific_digest() {
    use layer2_core::sandbox::SandboxCredentialSource as Source;
    use sha2::{Digest, Sha256};

    let mut managed = material(sandbox().owner, "managed");
    assert!(managed.matches_source());
    managed.github_route = Some(primary_route());
    assert!(managed.matches_source());
    managed.github_route.as_mut().unwrap().catalog_id.clear();
    assert!(!managed.matches_source());
    managed.github_route = None;
    managed.authority.expires_at.clear();
    assert!(!managed.matches_source());

    let digest = format!("{:x}", Sha256::digest(managed.value.expose().as_bytes()));
    managed.authority.provider_key_id = format!("provided-{digest}");
    for source in [
        Source::Binding {
            binding_id: "binding-catalog".into(),
            tool_endpoint: None,
        },
        Source::Provided {
            key_sha256: digest.clone(),
        },
    ] {
        let mut row = managed.clone();
        row.source = source;
        assert!(row.matches_source());
        row.github_route = Some(primary_route());
        assert!(!row.matches_source());
        row.github_route = None;
        row.value = SecretValue::new("changed".into());
        assert!(row.source.accepts(&row.authority));
        assert!(!row.matches_source());
    }
}

#[test]
fn ownership_and_connection_both_guard_retained_material() {
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
        ServiceConnectionSelection,
    };
    use layer3_adapter::{GithubRepositoryScope, GithubRepositoryScopeNeed};
    let mut parent = sandbox();
    let mut row = material(parent.owner.clone(), "provider");
    let accepts = |m: &CredentialMaterial, s: &layer2_core::sandbox::Sandbox| {
        owned_material(m.clone(), s).is_ok()
    };
    assert!(accepts(&row, &parent));
    row.github_route = Some(primary_route());
    assert!(!accepts(&row, &parent));
    parent.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new(crate::trigger::GITHUB_SERVICE),
                connection_id: "git-1".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "owner/repo".into(),
        },
    };
    row.source = parent.credential.source.clone();
    assert!(!accepts(&row, &parent));
    let mut route = primary_route();
    route.repository_scope = Some(GithubRepositoryScope {
        repository: "owner/repo".into(),
        required_scope: GithubRepositoryScopeNeed::Repo,
        manage_url: "https://example.invalid/keys/git-1".into(),
    });
    row.github_route = Some(route.clone());
    assert!(accepts(&row, &parent));
    for i in 0..8 {
        let mut bad = row.clone();
        match i {
            0 => bad.owner = SubjectId::new("foreign"),
            1 => bad.sandbox_id = SandboxId("other".into()),
            2 => bad.source = SandboxCredentialSource::Managed,
            3 => bad.authority.expires_at.clear(),
            4 => bad.github_route = None,
            _ => {
                let mut wrong = route.clone();
                let scope = wrong.repository_scope.as_mut().unwrap();
                match i {
                    5 => {
                        wrong.service_id = "git-2".into();
                        scope.manage_url = "https://example.invalid/keys/git-2".into();
                    }
                    6 => scope.repository = "owner/other".into(),
                    _ => scope.required_scope = GithubRepositoryScopeNeed::PublicRepo,
                }
                assert!(wrong.is_valid());
                bad.github_route = Some(wrong);
            }
        }
        assert!(!accepts(&bad, &parent));
    }
}
