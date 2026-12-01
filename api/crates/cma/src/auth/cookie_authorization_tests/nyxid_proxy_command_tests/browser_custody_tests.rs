#[tokio::test]
async fn exact_key_retry_under_a_fresh_proxy_assertion_replays_only_with_the_gated_writer() {
    // NyxID signs a new assertion (new jti) for every proxied request, so the
    // exact grant changes between an original request and its retry.
    let fixture = ResourceFixture::with_owner("owner").await;
    let legacy = proxy_auth(&fixture);
    let first = seed_assertion_grant(&fixture, "assertion-legacy-1").await;
    let retry = seed_assertion_grant(&fixture, "assertion-legacy-2").await;
    assert_ne!(first.id, retry.id);
    let original = admit_with(&fixture, legacy.clone(), &first, "legacy-key").await;
    let duplicate = admit_with(&fixture, legacy, &retry, "legacy-key").await;
    assert_ne!(
        original, duplicate,
        "legacy writers keep the per-assertion scope until the gate is enabled"
    );
    let legacy_command = fixture.store.get_command(&original).await.unwrap().unwrap();
    assert_eq!(
        legacy_command
            .receipt
            .envelope
            .authorization
            .replay_principal,
        None
    );

    let gated = proxy_auth(&fixture).with_proxy_replay_principal(true);
    let first = seed_assertion_grant(&fixture, "assertion-gated-1").await;
    let retry = seed_assertion_grant(&fixture, "assertion-gated-2").await;
    let original = admit_with(&fixture, gated.clone(), &first, "gated-key").await;
    let replayed = admit_with(&fixture, gated.clone(), &retry, "gated-key").await;
    assert_eq!(
        original, replayed,
        "the retry must replay the original command"
    );
    let command = fixture.store.get_command(&original).await.unwrap().unwrap();
    let authorization = &command.receipt.envelope.authorization;
    // Execution keeps the exact original grant; only replay uses the principal.
    assert_eq!(
        authorization.authority_id,
        format!(
            "nyxid-proxy:{}",
            first
                .id
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        )
    );
    let digest = Sha256::digest(
        serde_json::to_vec(&(
            "nyxid-proxy-replay-principal-v1",
            &first.issuer,
            &first.service_id,
            &first.subject,
            &first.owner_incarnation,
        ))
        .unwrap(),
    );
    assert_eq!(
        authorization.replay_principal,
        Some(format!("nyxid-proxy-principal:{digest:x}"))
    );
    // A different key from the same principal is still a distinct command.
    let other = admit_with(&fixture, gated.clone(), &retry, "gated-other-key").await;
    assert_ne!(original, other);
    // The recorded principal remains accepted for execution after a restart.
    proxy_auth(&fixture)
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .unwrap()
        .fence()
        .require_envelope(&command.receipt.envelope)
        .unwrap();
}

#[tokio::test]
async fn retained_proxy_command_accepts_only_its_derived_replay_principal() {
    let fixture = ResourceFixture::with_owner("owner").await;
    let auth = proxy_auth(&fixture);
    let grant = seed_grant(&fixture).await;
    let mut command = admitted(&fixture, auth, &grant).await;
    assert_eq!(
        command.receipt.envelope.authorization.replay_principal,
        None
    );
    let expected_authority = format!(
        "nyxid-proxy:{}",
        grant
            .id
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    assert_eq!(
        serde_json::to_value(&command.receipt.envelope.authorization).unwrap(),
        json!({"authority_id": expected_authority, "policy_revision": 1, "grant_revision": null})
    );
    let digest = Sha256::digest(
        serde_json::to_vec(&(
            "nyxid-proxy-replay-principal-v1",
            &grant.issuer,
            &grant.service_id,
            &grant.subject,
            &grant.owner_incarnation,
        ))
        .unwrap(),
    );
    command.receipt.envelope.authorization.replay_principal =
        Some(format!("nyxid-proxy-principal:{digest:x}"));
    let restarted = proxy_auth(&fixture);
    restarted
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .unwrap()
        .fence()
        .require_envelope(&command.receipt.envelope)
        .unwrap();
    restarted
        .authorize_command_revival(&fixture.access, &command)
        .await
        .unwrap()
        .require_command(&command)
        .unwrap();

    command.receipt.envelope.authorization.replay_principal = Some("tampered".into());
    assert!(restarted
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .is_err());
    assert!(restarted
        .authorize_command_revival(&fixture.access, &command)
        .await
        .is_err());
}

#[tokio::test]
async fn proxy_command_admission_restart_and_revival_preserve_proxy_authority_and_receipt() {
    let fixture = ResourceFixture::with_owner("owner").await;
    let auth = proxy_auth(&fixture);
    let grant = seed_grant(&fixture).await;
    let original_owner = fixture
        .identity
        .store
        .subject(&grant.subject)
        .await
        .unwrap()
        .unwrap();
    let command = admitted(&fixture, auth.clone(), &grant).await;
    let envelope = &command.receipt.envelope;
    assert!(envelope
        .authorization
        .authority_id
        .starts_with("nyxid-proxy:"));
    assert_eq!(envelope.source.kind, AgentSourceKind::Api);
    assert_eq!(
        envelope.owner,
        AgentOwner::Person {
            subject: grant.subject.clone()
        }
    );
    assert_eq!(
        envelope.actor,
        AgentActor::Api {
            subject: grant.subject.clone(),
            delegation_id: None
        }
    );

    // Only persisted grant and exact owner incarnation survive this adapter
    // restart. No original JWT or in-memory request is available to the worker.
    let restarted = proxy_auth(&fixture);
    let custody = restarted
        .retained_proxy_custody(&grant.subject, &envelope.authorization)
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
        restarted
            .resource_request_context(&request)
            .credential_source,
        request.credential_source
    );
    let proof = restarted
        .authorize_resource_command(&fixture.access, envelope)
        .await
        .unwrap();
    proof.fence().require_envelope(envelope).unwrap();
    restarted
        .authorize_command_revival(&fixture.access, &command)
        .await
        .unwrap()
        .require_command(&command)
        .unwrap();
    let again = service(&fixture, restarted.clone())
        .admit(
            &context(&restarted, &grant, OWNER_TOKEN),
            OWNER_TOKEN,
            CommandSubmissionSource::Api,
            submission("proxy-request"),
        )
        .await
        .unwrap();
    assert_eq!(again.receipt.command_id, envelope.command_id);
    assert_eq!(again.receipt.response_id, command.receipt.response_id);
    fixture.identity.assert_unchanged(&original_owner).await;

    let audits = fixture
        .store
        .command_authorization_audits(&envelope.command_id, &PageRequest::new(20, None).unwrap())
        .await
        .unwrap();
    assert_eq!(audits.items.len(), 1);
    assert_eq!(audits.items[0].credential_authority, envelope.authorization);
    for serialized in [
        serde_json::to_string(&command).unwrap(),
        serde_json::to_string(&grant).unwrap(),
        serde_json::to_string(&audits.items).unwrap(),
    ] {
        for secret in [
            OWNER_TOKEN,
            "must-not-leak-refresh-token",
            "must-not-leak-client-secret",
        ] {
            assert!(
                !serialized.contains(secret),
                "credential must not enter durable command or grant records"
            );
        }
    }
}

#[tokio::test]
async fn provider_permission_growth_cannot_expand_the_original_proxy_ceiling() {
    let fixture = ResourceFixture::with_owner("owner").await;
    let auth = proxy_auth(&fixture);
    let grant = seed_grant(&fixture).await;
    let command = admitted(&fixture, auth.clone(), &grant).await;
    *fixture.identity.control.introspection.write().await =
        Reply::json(json!({"active":true,"sub":"owner","permissions":["cma:*"]}));
    let restarted = proxy_auth(&fixture);
    let caller = restarted
        .authorize_command(&command.receipt.envelope)
        .await
        .unwrap();
    assert_eq!(caller.authorization, grant.authorization);
    assert!(!caller.authorization.allows(Capability::ManageOwnBots));
    assert!(!caller.authorization.allows(Capability::CreateSandbox));
    let proof = restarted
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .unwrap();
    assert_eq!(proof.caller().authorization, grant.authorization);

    let mut broadened = grant.clone();
    broadened.authorization = crate::permissions::capabilities_from_permissions(["cma:*"]);
    assert!(!fixture
        .identity
        .store
        .insert_proxy_grant(broadened)
        .await
        .unwrap());
    assert_eq!(
        fixture.identity.store.proxy_grant(&grant.id).await.unwrap(),
        Some(grant.clone())
    );
    assert_eq!(
        restarted
            .authorize_command(&command.receipt.envelope)
            .await
            .unwrap()
            .authorization,
        grant.authorization
    );
}

#[tokio::test]
async fn loss_of_owner_credentials_and_replacement_sign_in_revoke_old_proxy_commands() {
    for replacement in [false, true] {
        let fixture = ResourceFixture::with_owner("owner").await;
        let auth = proxy_auth(&fixture);
        let grant = seed_grant(&fixture).await;
        let command = admitted(&fixture, auth.clone(), &grant).await;
        if replacement {
            let next = fixture.identity.seed().await;
            assert_ne!(next.incarnation, grant.owner_incarnation);
        } else {
            let mut owner = fixture
                .identity
                .store
                .subject(&grant.subject)
                .await
                .unwrap()
                .unwrap();
            owner.tokens = None;
            owner.token_generation += 1;
            owner.revision += 1;
            fixture.identity.store.put_subject(owner).await.unwrap();
        }
        let restarted = proxy_auth(&fixture);
        assert!(restarted
            .authorize_command(&command.receipt.envelope)
            .await
            .is_err());
        assert!(restarted
            .authorize_resource_command(&fixture.access, &command.receipt.envelope)
            .await
            .is_err());
        assert!(restarted
            .authorize_command_revival(&fixture.access, &command)
            .await
            .is_err());
        assert_eq!(
            fixture
                .store
                .get_command(&command.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(command)
        );
    }
}
