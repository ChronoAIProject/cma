use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{RetirementAuthorityVersion, RetirementCredentialRecovery};

struct ScopedTokens(
    Mutex<Option<RetirementAuthorityObservation>>,
    Option<RetirementAuthorityVersion>,
);

fn observe(version: RetirementAuthorityVersion) -> RetirementAuthorityObservation {
    RetirementAuthorityObservation {
        version,
        consent_scope: version.scope,
    }
}

fn begin_retirement(sandbox: &mut Sandbox) {
    let now = SystemTime::now();
    let lease = ActiveOpLease::successor(
        sandbox.operation_lease(),
        "fixture-retirement".into(),
        MajorOpKind::RetireSandbox,
        "fixture-member".into(),
        mongodb::bson::DateTime::from_system_time(now).timestamp_millis(),
    )
    .unwrap();
    sandbox.begin_retirement(rfc3339_at(now), lease).unwrap();
}

#[async_trait::async_trait]
impl OwnerTokenSource for ScopedTokens {
    async fn retirement_access(
        &self,
        _: &SubjectId,
    ) -> Option<cma_auth::person_access::StoredAccess> {
        use cma_auth::person_access::StoredAccess;
        Some(if self.0.lock().unwrap().is_some() {
            StoredAccess::Working
        } else {
            StoredAccess::Absent
        })
    }

    async fn retirement_baseline(
        &self,
        _: &Sandbox,
    ) -> Result<Option<RetirementAuthorityVersion>, CredentialError> {
        Ok(self.1)
    }

    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .map(|_| SecretValue::new("fixture-owner-authority".into())))
    }

    async fn retirement_authority_version(
        &self,
        _: &Sandbox,
        _: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        Ok(*self.0.lock().unwrap())
    }
}

#[tokio::test]
async fn missing_owner_token_uses_exact_issuance_scope_on_revoke() {
    let (base_url, provider, server) = provider().await;
    let original = RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 1,
        token_generation: None,
    };
    let tokens = Arc::new(ScopedTokens(Mutex::new(Some(observe(original))), None));
    let custody = Arc::new(MemoryCustody::default());
    let controller = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), base_url, "test")),
        tokens.clone(),
        custody.clone(),
    )
    .with_retirement_reauthorization(true);
    let mut row = sandbox();
    let issued = protected_issue(&controller, &row, 1).await.unwrap();
    assert_eq!(
        custody
            .intent
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .owner_authority,
        Some(original)
    );
    row.status = SandboxStatus::Retiring;
    row.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "fixture-retirement".into(),
            MajorOpKind::RetireSandbox,
            "fixture-member".into(),
            1,
        )
        .unwrap(),
    ));
    row.credential.key_generation = 1;
    let id = &issued.authority.provider_key_id;
    *tokens.0.lock().unwrap() = None;
    assert_eq!(
        controller.revoke(&row, id).await,
        Err(CredentialError::OwnerReauthorization {
            previous: original,
            missing: true,
        })
    );
    assert!(matches!(
        controller.revoke(&row, "different-key").await,
        Err(CredentialError::Security(_))
    ));
    let admitted = RetirementAuthorityVersion {
        grant: [3; 16],
        granted_at_ms: 4,
        ..original
    };
    row.work.retirement_credential_recovery = Some(RetirementCredentialRecovery {
        expected_scope: original.scope,
        newer_than_ms: original.granted_at_ms,
        previous_token_generation: None,
        authorization_updated: false,
        admitted: Some(admitted),
    });
    *tokens.0.lock().unwrap() = Some(observe(RetirementAuthorityVersion {
        scope: [5; 32],
        ..admitted
    }));
    assert_eq!(
        controller.revoke(&row, id).await,
        Err(CredentialError::OwnerReauthorization {
            previous: admitted,
            missing: false,
        })
    );
    assert!(provider.revoked.lock().unwrap().is_empty());
    *tokens.0.lock().unwrap() = Some(observe(admitted));
    controller.revoke(&row, id).await.unwrap();
    assert_eq!(
        provider.revoked.lock().unwrap().as_slice(),
        std::slice::from_ref(id)
    );
    server.abort();
}

#[tokio::test]
async fn paused_retirement_keeps_rotated_and_legacy_keys_with_no_issuance_authority() {
    let (base_url, provider, server) = provider().await;
    let baseline = RetirementAuthorityVersion {
        grant: [0; 16],
        scope: [3; 32],
        granted_at_ms: 0,
        token_generation: Some(7),
    };
    let tokens = Arc::new(ScopedTokens(Mutex::new(None), Some(baseline)));
    let custody = Arc::new(MemoryCustody::default());
    let controller = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), base_url, "test")),
        tokens.clone(),
        custody.clone(),
    )
    .with_retirement_reauthorization(true);
    let mut row = sandbox();
    row.status = SandboxStatus::Paused;
    begin_retirement(&mut row);
    row.credential.key_generation = 2;
    let original = material(row.owner.clone(), "legacy-key");
    custody.seed_retained(original).unwrap();
    row.credential
        .queue_revoke("rotated-key".into(), row.updated_at.clone());
    for id in ["legacy-key", "rotated-key"] {
        assert_eq!(
            controller.revoke(&row, id).await,
            Err(CredentialError::OwnerReauthorization {
                previous: baseline,
                missing: true,
            })
        );
    }
    assert!(matches!(
        controller.revoke(&row, "unknown-key").await,
        Err(CredentialError::Security(_))
    ));
    assert!(provider.revoked.lock().unwrap().is_empty());
    let admitted = RetirementAuthorityVersion {
        grant: [7; 16],
        token_generation: Some(8),
        granted_at_ms: 1,
        ..baseline
    };
    row.work.retirement_credential_recovery = Some(RetirementCredentialRecovery {
        expected_scope: baseline.scope,
        newer_than_ms: i64::MAX as u64,
        previous_token_generation: baseline.token_generation,
        authorization_updated: false,
        admitted: Some(admitted),
    });
    *tokens.0.lock().unwrap() = Some(observe(admitted));
    for id in ["legacy-key", "rotated-key"] {
        controller.revoke(&row, id).await.unwrap();
    }
    assert_eq!(
        provider.revoked.lock().unwrap().as_slice(),
        ["legacy-key", "rotated-key"]
    );
    server.abort();
}

#[tokio::test]
async fn retirement_revalidates_a_legacy_admission_before_revoking_its_key() {
    let (base_url, provider, server) = provider().await;
    let admitted = RetirementAuthorityVersion {
        grant: [7; 16],
        scope: [3; 32],
        granted_at_ms: 10,
        token_generation: None,
    };
    let baseline = RetirementAuthorityVersion {
        grant: [0; 16],
        scope: [4; 32],
        granted_at_ms: 0,
        token_generation: Some(8),
    };
    let current = RetirementAuthorityVersion {
        scope: baseline.scope,
        token_generation: baseline.token_generation,
        ..admitted
    };
    let tokens = Arc::new(ScopedTokens(Mutex::new(None), Some(baseline)));
    let controller = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), base_url, "test")),
        tokens.clone(),
        Arc::new(MemoryCustody::default()),
    )
    .with_retirement_reauthorization(true);
    let mut row = sandbox();
    begin_retirement(&mut row);
    row.credential
        .queue_revoke("original-key".into(), row.updated_at.clone());
    row.work.retirement_credential_recovery = Some(RetirementCredentialRecovery {
        expected_scope: admitted.scope,
        newer_than_ms: admitted.granted_at_ms - 1,
        previous_token_generation: None,
        authorization_updated: false,
        admitted: Some(admitted),
    });
    assert_eq!(
        controller.revoke(&row, "original-key").await,
        Err(CredentialError::OwnerReauthorization {
            previous: baseline,
            missing: true,
        })
    );

    *tokens.0.lock().unwrap() = Some(observe(current));
    assert_eq!(
        controller.revoke(&row, "original-key").await,
        Err(CredentialError::OwnerReauthorization {
            previous: current,
            missing: false,
        })
    );

    let revalidated = RetirementAuthorityObservation {
        version: current,
        consent_scope: admitted.scope,
    };
    let replacement = RetirementAuthorityVersion {
        grant: [8; 16],
        granted_at_ms: current.granted_at_ms + 1,
        ..current
    };
    *tokens.0.lock().unwrap() = Some(observe(replacement));
    assert_eq!(
        controller.revoke(&row, "original-key").await,
        Err(CredentialError::RetirementAuthorityReplaced(replacement))
    );

    *tokens.0.lock().unwrap() = Some(RetirementAuthorityObservation {
        version: RetirementAuthorityVersion {
            scope: [5; 32],
            ..current
        },
        ..revalidated
    });
    assert_eq!(
        controller.revoke(&row, "original-key").await,
        Err(CredentialError::OwnerReauthorization {
            previous: baseline,
            missing: true,
        })
    );

    *tokens.0.lock().unwrap() = Some(revalidated);
    assert!(matches!(
        controller.revoke(&row, "different-key").await,
        Err(CredentialError::Security(_))
    ));
    assert!(provider.revoked.lock().unwrap().is_empty());

    controller.revoke(&row, "original-key").await.unwrap();
    assert_eq!(
        provider.revoked.lock().unwrap().as_slice(),
        ["original-key"]
    );
    server.abort();
}

#[tokio::test]
async fn the_application_only_ends_displaced_managed_keys_after_owner_absence() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new().fallback({
        let requests = requests.clone();
        move |request: axum::extract::Request| async move {
            let path = request.uri().path();
            requests.lock().unwrap().push(path.to_owned());
            if path.starts_with("/oauth/") {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            }
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tokens = Arc::new(ScopedTokens(Mutex::new(None), None));
    let controller = ManagedSandboxCredentials::new(
        Arc::new(
            KeyIssuer::new(reqwest::Client::new(), base, "test")
                .with_client_retirement("client", "fixture"),
        ),
        tokens.clone(),
        Arc::new(MemoryCustody::default()),
    );
    let mut row = sandbox();
    row.credential
        .queue_revoke("former".into(), row.updated_at.clone());
    let debt = &row.credential.revoke_debt[0];
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    for pending in [false, true] {
        let mut live = row.clone();
        let key = Some(material(row.owner.clone(), "former").authority);
        if pending {
            live.credential.pending = key;
        } else {
            live.credential.current = key;
        }
        assert!(controller
            .revoke_for_maintenance(&live, debt, deadline, &|| true)
            .await
            .is_err());
    }
    assert!(controller.revoke(&row, "unrelated").await.is_err());
    let between = crate::sandbox::credential::BetweenRenewals::new(&row.owner).await;
    let stopped = ManagedSandboxCredentials::new(
        controller.issuer.clone(),
        between.clone(),
        Arc::new(MemoryCustody::default()),
    );
    for unreadable in [false, true] {
        between.store.set_unavailable(unreadable);
        assert_eq!(
            stopped
                .revoke_for_maintenance(&row, debt, deadline, &|| true)
                .await,
            Err(CredentialError::RenewalAuthorityUnavailable)
        );
    }
    assert_eq!(between.observed.load(Ordering::SeqCst), 2);
    assert_eq!(
        controller
            .revoke_for_maintenance(&row, debt, deadline, &|| false)
            .await,
        Err(CredentialError::RenewalAuthorityUnavailable)
    );
    assert!(requests.lock().unwrap().is_empty());
    controller
        .revoke_for_maintenance(&row, debt, deadline, &|| true)
        .await
        .unwrap();
    *tokens.0.lock().unwrap() = Some(observe(RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 1,
        token_generation: None,
    }));
    assert!(controller
        .revoke_for_maintenance(&row, debt, deadline, &|| true)
        .await
        .is_err());
    assert_eq!(
        *requests.lock().unwrap(),
        ["/oauth/client-keys/former", "/api/v1/api-keys/former"]
    );
    server.abort();
}

#[tokio::test]
async fn an_unreadable_original_grant_keeps_a_missing_retirement_grant_retryable() {
    struct Unreadable;
    #[async_trait::async_trait]
    impl OwnerTokenSource for Unreadable {
        async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
            Err("lookup unavailable".into())
        }

        async fn retirement_token(&self, _: &Sandbox) -> Result<Option<SecretValue>, String> {
            Ok(None)
        }

        async fn retirement_access(
            &self,
            _: &SubjectId,
        ) -> Option<cma_auth::person_access::StoredAccess> {
            panic!("a failed lookup cannot authorize the application path")
        }
    }
    let controller = ManagedSandboxCredentials::new(
        Arc::new(
            KeyIssuer::new(
                reqwest::Client::new(),
                "https://issuer.example.test",
                "test",
            )
            .with_client_retirement("client", "fixture"),
        ),
        Arc::new(Unreadable),
        Arc::new(MemoryCustody::default()),
    )
    .with_retirement_reauthorization(true);
    let mut row = sandbox();
    begin_retirement(&mut row);
    assert_eq!(
        controller.revoke(&row, "former").await,
        Err(CredentialError::Unavailable("lookup unavailable".into()))
    );
}

#[path = "retirement_claim_tests.rs"]
mod retirement_claim_tests;
