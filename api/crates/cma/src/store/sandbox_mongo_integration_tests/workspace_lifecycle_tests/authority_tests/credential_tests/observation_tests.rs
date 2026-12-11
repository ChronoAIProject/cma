use super::*;

async fn uncertain(fixture: &mut Fixture) {
    let original = fixture.issue(1);
    fixture.prepare().await.stall_body();
    original.abort();
    assert!(original.await.unwrap_err().is_cancelled());
    fixture.takeover().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lost_dispatch_result_stays_uncertain_without_any_provider_call() {
    let mut fixture = Fixture::new("mint_lost_result_terminal").await;
    uncertain(&mut fixture).await;
    let calls = fixture.peer.count();
    assert!(matches!(
        fixture.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    // An independent successor with a changed provider endpoint gets the same answer.
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let custody = Arc::new(
        MongoSandboxCredentialStore::open(&client, &fixture.name, "work-contract", &fixture.key)
            .await
            .unwrap(),
    );
    let replacement = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &replacement.origin,
        "work-contract",
    ));
    let controller = ManagedSandboxCredentials::new(issuer, Arc::new(Tokens), custody.clone());
    let independent = MongoSandboxStore::open(&client, &fixture.name)
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .issue_with(independent, custody, controller, 1)
            .await
            .unwrap()
            .unwrap(),
        Err(CredentialError::Uncertain)
    ));
    assert_eq!(replacement.count(), 0);
    assert_eq!(fixture.peer.count(), calls);
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(fixture.peer.count_route("GET", "/api/v1/api-keys"), 0);
    let raw = fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("sandbox_credential_issuance")
        .find_one(doc! {"_id":fixture.claim.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(raw.get("last_observation").is_none());
    assert_eq!(raw["record"]["state"].as_str(), Some("unknown"));
    let intent = fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(intent.generation, 1);
    assert!(fixture
        .custody
        .get(&fixture.claim.id, 1)
        .await
        .unwrap()
        .is_none());
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn successor_cannot_store_a_result_using_predecessor_dispatch_custody() {
    let mut fixture = Fixture::new("mint_original_result_authority").await;
    uncertain(&mut fixture).await;
    let intent = fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    let material = CredentialMaterial {
        source: Default::default(),
        github_route: None,
        sandbox_id: fixture.claim.id.clone(),
        owner: fixture.claim.owner.clone(),
        authority: layer2_core::sandbox::SandboxCredentialAuthority {
            generation: intent.generation,
            provider_key_id: "fixture-provider-key".into(),
            provider_state_version: 7,
            issued_at: intent.created_at.clone(),
            expires_at: at(3600),
            grant_fingerprint: "a".repeat(64),
        },
        value: SecretValue::new(format!("fixture_{}", uuid::Uuid::new_v4())),
    };
    assert_ne!(
        fixture.claim.operation_lease().unwrap().op_fence,
        intent.original_fence
    );
    assert!(fixture
        .custody
        .accept_issuance(&fixture.claim, &intent, &material)
        .await
        .is_err());
    assert_eq!(
        fixture.custody.issuance(&fixture.claim).await.unwrap(),
        Some(intent)
    );
    assert!(fixture
        .custody
        .get(&fixture.claim.id, 1)
        .await
        .unwrap()
        .is_none());
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    fixture.cleanup().await;
}
