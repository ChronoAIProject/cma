#[tokio::test]
async fn current_provider_permission_removal_refuses_proxy_execution_and_revival() {
    for inactive in [false, true] {
        let fixture = ResourceFixture::with_owner("owner").await;
        let auth = proxy_auth(&fixture);
        let grant = seed_grant(&fixture).await;
        let command = admitted(&fixture, auth.clone(), &grant).await;
        *fixture.identity.control.introspection.write().await =
            Reply::json(json!({"active":!inactive,"sub":"owner","permissions":[]}));
        assert!(auth
            .authorize_resource_command(&fixture.access, &command.receipt.envelope)
            .await
            .is_err());
        assert!(auth
            .authorize_command_revival(&fixture.access, &command)
            .await
            .is_err());
        assert!(auth
            .authorize_command(&command.receipt.envelope)
            .await
            .is_err());
        assert!(service(&fixture, auth.clone())
            .admit(
                &context(&auth, &grant, OWNER_TOKEN),
                OWNER_TOKEN,
                CommandSubmissionSource::Api,
                submission("after-revocation"),
            )
            .await
            .is_err());
    }
}

#[tokio::test]
async fn malformed_and_foreign_grants_cannot_borrow_matching_owner_credentials() {
    for foreign in ["issuer", "service", "subject", "incarnation", "digest"] {
        let fixture = ResourceFixture::with_owner("owner").await;
        let auth = proxy_auth(&fixture);
        let original = seed_grant(&fixture).await;
        let mut grant = original.clone();
        grant.assertion_id = format!("foreign-{foreign}");
        match foreign {
            "issuer" => grant.issuer = "https://another-issuer.example".into(),
            "service" => grant.service_id = "another-service".into(),
            "subject" => grant.subject = SubjectId::new("another-owner"),
            "incarnation" => grant.owner_incarnation = "another-incarnation".into(),
            "digest" => {}
            _ => unreachable!(),
        }
        grant.id = grant_id(&grant);
        if foreign == "digest" {
            grant.id[0] ^= 1;
            assert!(fixture
                .identity
                .store
                .insert_proxy_grant(grant)
                .await
                .is_err());
            continue;
        }
        assert!(fixture
            .identity
            .store
            .insert_proxy_grant(grant.clone())
            .await
            .unwrap());
        let mut request = context(&auth, &original, OWNER_TOKEN);
        request.credential_source = CredentialSource::IdentityProxy {
            grant_digest: grant.id,
        };
        assert!(
            service(&fixture, auth)
                .admit(
                    &request,
                    OWNER_TOKEN,
                    CommandSubmissionSource::Api,
                    submission("foreign-request"),
                )
                .await
                .is_err(),
            "foreign {foreign} must not provide command custody"
        );
    }
}

#[tokio::test]
async fn altered_command_authority_or_actor_cannot_reuse_proxy_custody() {
    let fixture = ResourceFixture::with_owner("owner").await;
    let auth = proxy_auth(&fixture);
    let grant = seed_grant(&fixture).await;
    let command = admitted(&fixture, auth.clone(), &grant).await;
    for change in [
        "policy",
        "grant_revision",
        "missing",
        "malformed",
        "human",
        "foreign_actor",
    ] {
        let mut envelope = command.receipt.envelope.clone();
        match change {
            "policy" => envelope.authorization.policy_revision += 1,
            "grant_revision" => envelope.authorization.grant_revision = Some(1),
            "missing" => {
                envelope.authorization.authority_id = format!("nyxid-proxy:{}", "00".repeat(32))
            }
            "malformed" => envelope.authorization.authority_id = "nyxid-proxy:invalid".into(),
            "human" => {
                envelope.actor = AgentActor::Human {
                    subject: grant.subject.clone(),
                }
            }
            "foreign_actor" => {
                envelope.actor = AgentActor::Api {
                    subject: SubjectId::new("another-owner"),
                    delegation_id: None,
                }
            }
            _ => unreachable!(),
        }
        assert!(auth.authorize_command(&envelope).await.is_err(), "{change}");
        assert!(
            auth.authorize_resource_command(&fixture.access, &envelope)
                .await
                .is_err(),
            "{change}"
        );
    }
}

#[tokio::test]
async fn proxy_admission_rejects_wrong_credential_or_permissions_outside_saved_grant() {
    let fixture = ResourceFixture::with_owner("owner").await;
    let auth = proxy_auth(&fixture);
    let grant = seed_grant(&fixture).await;
    *fixture.identity.control.introspection.write().await =
        Reply::json(json!({"active":true,"sub":"owner","permissions":["cma:*"]}));
    for change in ["credential", "capabilities", "grant", "human"] {
        let mut context = context(&auth, &grant, OWNER_TOKEN);
        let mut credential = OWNER_TOKEN;
        match change {
            "credential" => credential = "unrelated-owner-credential",
            "capabilities" => {
                context.caller.authorization =
                    crate::permissions::capabilities_from_permissions(["cma:*"])
            }
            "grant" => {
                context.credential_source = CredentialSource::IdentityProxy {
                    grant_digest: [0; 32],
                }
            }
            "human" => {
                context.actor = AgentActor::Human {
                    subject: grant.subject.clone(),
                }
            }
            _ => unreachable!(),
        }
        assert!(
            service(&fixture, auth.clone())
                .admit(
                    &context,
                    credential,
                    CommandSubmissionSource::Api,
                    submission(change),
                )
                .await
                .is_err(),
            "{change}"
        );
    }
}

#[tokio::test]
async fn owner_token_rotation_preserves_proxy_grant_but_disabling_proxy_auth_revokes_it() {
    let fixture = ResourceFixture::with_owner("owner").await;
    let auth = proxy_auth(&fixture);
    let grant = seed_grant(&fixture).await;
    let command = admitted(&fixture, auth.clone(), &grant).await;
    let mut owner = fixture
        .identity
        .store
        .subject(&grant.subject)
        .await
        .unwrap()
        .unwrap();
    owner.tokens.as_mut().unwrap().access_token = SecretValue::new("rotated-owner-token".into());
    owner.token_generation += 1;
    owner.revision += 1;
    fixture.identity.store.put_subject(owner).await.unwrap();
    let restarted = proxy_auth(&fixture);
    let custody = restarted
        .retained_proxy_custody(&grant.subject, &command.receipt.envelope.authorization)
        .await
        .unwrap();
    let request = restarted.verify_proxy_custody(&custody).await.unwrap();
    assert_eq!(
        request.credential_source,
        CredentialSource::IdentityProxy {
            grant_digest: grant.id
        }
    );
    assert_eq!(
        request.delegated_credential.as_deref(),
        Some("rotated-owner-token")
    );
    restarted
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .unwrap();
    let disabled = AuthState::with_store(
        fixture.identity.auth.fixture_mode().clone(),
        None,
        fixture.identity.store.clone(),
    )
    .with_agent_key_service(Some(SERVICE.into()));
    assert!(disabled
        .authorize_command(&command.receipt.envelope)
        .await
        .is_err());
    assert!(disabled
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .is_err());
}
