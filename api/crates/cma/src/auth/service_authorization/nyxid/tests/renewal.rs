use super::*;

#[tokio::test]
async fn expired_owner_approval_renews_only_the_live_approved_services() {
    use cma_auth::auth::keys::{KeyIssuer, KeyIssuerError};
    use cma_auth::auth::owner_renewal_rules::ApprovalBearerRoute;
    use layer2_core::sandbox::agent_io::{AgentAuthorizationRevision, CommandAuthorizationError};

    let f = Fixture::new().await;
    let owner = SubjectId::new("owner");
    let original = AgentAuthorizationRevision {
        authority_id: format!("owner-api:{}:100", "a".repeat(64)),
        policy_revision: 1,
        grant_revision: None,
        replay_principal: None,
    };
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(101);
    assert_eq!(
        f.auth
            .owner_approval_bearer_route(Some(&original), now)
            .unwrap(),
        ApprovalBearerRoute::Expired,
    );
    assert_eq!(
        f.auth
            .owner_approval_bearer_route(Some(&original), now - Duration::from_secs(1))
            .unwrap(),
        ApprovalBearerRoute::Boundary,
    );
    let approved = 1_790_000_000_000_i64;
    let token = f.auth.sandbox_renewal_owner_token(&owner).await.unwrap();
    assert_eq!(token.expose(), "retained-fixture");
    assert!(matches!(
        f.auth
            .sandbox_renewal_owner_token(&SubjectId::new("somebody-else"))
            .await,
        Err(CommandAuthorizationError::RenewalRequired)
    ));
    let AuthMode::Provider { base_url, .. } = f.auth.fixture_mode() else {
        panic!("expected the fixture provider");
    };
    let issuer = KeyIssuer::new(reqwest::Client::new(), base_url, "test");
    let mut provider_grant = grant(&[DRIVE, GITHUB], None);
    provider_grant["id"] = json!("00000000-0000-4000-8000-000000000003");
    provider_grant["granted_at"] = json!("2027-01-01T00:00:00Z");
    let exact_id = uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000003")
        .unwrap()
        .into_bytes();
    let other_id = uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000004")
        .unwrap()
        .into_bytes();
    let services = [ServiceId::new("api-drive")];
    for scenario in [
        "disabled",
        "disabled_and_back",
        "withdrawn",
        "service_removed",
        "replacement_consent",
        "legacy_later_consent",
        "active",
    ] {
        *f.peer.people.lock().await = match scenario {
            "disabled" => json!([{"subject":"owner","active":false}]),
            "disabled_and_back" => {
                json!([{"subject":"owner","active":true,"last_disabled_at":"2027-02-01T00:00:00Z"}])
            }
            _ => json!([{"subject":"owner","active":true}]),
        };
        *f.peer.services.lock().await = if scenario == "service_removed" {
            json!({"services":[service(GITHUB,"api-github")]})
        } else {
            json!({"services":[service(DRIVE,"api-drive"),service(GITHUB,"api-github")]})
        };
        *f.peer.consents.lock().await = if scenario == "withdrawn" {
            json!({"consents":[]})
        } else {
            json!({"consents":[provider_grant.clone()]})
        };
        let prepared = issuer
            .prepare_mint("sandbox-renewal-test", &owner, token.expose(), &services)
            .await;
        if scenario == "service_removed" {
            assert!(
                matches!(prepared, Err(KeyIssuerError::ServiceNotGranted(service)) if service == services[0])
            );
        } else {
            let prepared = prepared.unwrap();
            assert_eq!(prepared.allowed_service_ids(), &[DRIVE.to_owned()]);
            let required = prepared
                .allowed_service_ids()
                .iter()
                .cloned()
                .map(ServiceId::new)
                .collect();
            let recorded_id = match scenario {
                "legacy_later_consent" => None,
                "replacement_consent" => Some(Some(other_id)),
                _ => Some(Some(exact_id)),
            };
            let allowed = f
                .auth
                .require_sandbox_renewal_authority(&owner, &token, approved, recorded_id, &required)
                .await;
            if scenario == "active" {
                assert_eq!(allowed, Ok(()));
                assert_eq!(prepared.dispatch().await.unwrap().id, "sandbox-renewal-key");
                continue;
            }
            assert_eq!(
                allowed,
                Err(CommandAuthorizationError::RenewalRequired),
                "{scenario}"
            );
        }
        assert!(f.peer.mints.lock().await.is_empty(), "{scenario}");
    }
    let mints = f.peer.mints.lock().await;
    assert_eq!(mints.len(), 1);
    assert_eq!(mints[0]["allowed_service_ids"], json!([DRIVE]));
    assert_eq!(mints[0]["allow_all_services"], json!(false));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_maintenance_renews_a_key_after_its_approval_bearer_was_purged() {
    use crate::sandbox::worker::credential_rotation::{
        CredentialMaintenanceGrant, HISTORICAL_CREDENTIAL_WIRE_FENCE,
    };
    use crate::sandbox::{
        CredentialError, ManagedSandboxCredentials, OwnerTokenSource, ServiceAccessOwnerTokens,
    };
    use crate::store::MongoSandboxCredentialStore;
    use cma_auth::auth::keys::KeyIssuer;
    use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
    use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
    use layer2_core::sandbox::SandboxEventKind;
    use mongodb::bson::{doc, Document};

    let f = Fixture::new().await;
    let mut provider_grant = grant(&[DRIVE, GITHUB], None);
    provider_grant["id"] = json!("00000000-0000-4000-8000-000000000003");
    provider_grant["granted_at"] = json!("2026-01-01T00:00:00Z");
    *f.peer.consents.lock().await = json!({"consents":[provider_grant]});
    let (client, database, store, original) =
        crate::store::agent_access_requests::tests::approved_scoped_fixture().await;
    store
        .fail_access_request(original.lease.as_ref().unwrap(), "fixture_complete")
        .await
        .unwrap();
    let before = store
        .get_sandbox(&original.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.owner, SubjectId::new("owner"));
    // The persisted approval outlives its dated API bearer and its custody.
    let saved = store
        .replace_agent_service_access_with_consent(
            &before.owner,
            &original.requester.agent_id,
            vec![ServiceId::new("api-drive")],
            before.credential.effective_reaches(),
            &[],
            AgentAuthorizationRevision {
                authority_id: format!("owner-api:{}:100", "a".repeat(64)),
                policy_revision: 1,
                grant_revision: None,
                replay_principal: None,
            },
            "expired-owner-renewal",
            Some(Some(
                uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000003")
                    .unwrap()
                    .into_bytes(),
            )),
        )
        .await
        .unwrap();
    let claimed = store
        .claim_access_request("owner-api-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, saved.id);
    store
        .grant_live_access_request_services(claimed.lease.as_ref().unwrap())
        .await
        .unwrap();
    let sandbox = store.get_sandbox(&before.id).await.unwrap().unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    rows.update_one(
        doc! {"_id": sandbox.id.as_str()},
        doc! {"$set": {
            "owner_epoch": 2_i64,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
        }},
    )
    .await
    .unwrap();
    let grant = CredentialMaintenanceGrant {
        member: "renewal-manager".into(),
        owner_epoch: 2,
        generation: i64::try_from(runtime.provision_generation.unwrap()).unwrap(),
        boot_id: runtime.boot_id.clone().unwrap(),
        write_fence: i64::try_from(
            sandbox
                .operation_lease()
                .map_or(HISTORICAL_CREDENTIAL_WIRE_FENCE, |lease| lease.op_fence),
        )
        .unwrap(),
        lease_until_ms: store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap()
            + 15_000,
    };
    let custody =
        Arc::new(MongoSandboxCredentialStore::open_maintenance_fixture(&client, &database).await);
    let AuthMode::Provider { base_url, .. } = f.auth.fixture_mode() else {
        panic!("expected the fixture provider");
    };
    let tokens = ServiceAccessOwnerTokens::new(f.auth.clone(), store.clone());
    let controller = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), base_url, "test")),
        tokens.clone(),
        custody.clone(),
    );
    let boundary = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
    assert!(matches!(
        tokens
            .maintenance_owner_token(&sandbox, &|| boundary - Duration::from_secs(1))
            .await,
        Err(CredentialError::RenewalApprovalRequired)
    ));
    assert!(matches!(
        tokens.maintenance_owner_token(&sandbox, &|| boundary).await,
        Err(CredentialError::RenewalAuthorityUnavailable)
    ));
    let samples = std::sync::atomic::AtomicUsize::new(0);
    let crossed = || match samples.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
        0 => boundary - Duration::from_millis(1),
        1 => boundary + Duration::from_millis(1),
        _ => panic!("the claim sampled more than two times"),
    };
    assert!(matches!(
        tokens.maintenance_owner_token(&sandbox, &crossed).await,
        Err(CredentialError::RenewalAuthorityUnavailable)
    ));
    assert_eq!(samples.into_inner(), 2);
    assert!(tokens
        .maintenance_owner_token(&sandbox, &|| boundary + Duration::from_secs(1))
        .await
        .unwrap()
        .expired_api_approval
        .is_some());
    let stored_approval = store
        .credential_scope_approval(&sandbox)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored_approval.provider_consent_id,
        Some(Some(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000003")
                .unwrap()
                .into_bytes()
        ))
    );

    assert!(store
        .claim_credential_maintenance(&sandbox, &grant)
        .await
        .unwrap());
    // A listing 503 occurred before any durable mutation intent or provider POST.
    *f.peer.services_status.lock().await = StatusCode::SERVICE_UNAVAILABLE;
    let refused = controller
        .issue_for_maintenance(
            &custody,
            &sandbox,
            &grant,
            SystemTime::now(),
            tokio::time::Instant::now() + Duration::from_secs(12),
        )
        .await;
    assert!(matches!(
        refused,
        Err(CredentialError::RenewalAuthorityUnavailable)
    ));
    assert!(f.peer.mints.lock().await.is_empty());
    store
        .defer_credential_renewal(&sandbox, &grant, false)
        .await
        .unwrap();
    let hold = rows
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!hold.contains_key("credential_maintenance"));
    let hold = hold.get_document("credential_renewal").unwrap();
    assert_eq!(hold.get_i64("failures").unwrap(), 1);
    assert!(!hold.get_bool("notice").unwrap());
    assert!(!store
        .sandbox_events(&sandbox.id, 0, 50)
        .await
        .unwrap()
        .iter()
        .any(|event| {
            matches!(
                event.kind,
                SandboxEventKind::CredentialRenewalApprovalRequired { .. }
            )
        }));
    let due = hold.get_i64("retry_at_ms").unwrap();
    assert!(!store
        .claim_credential_maintenance(&sandbox, &grant)
        .await
        .unwrap());
    assert!(due >= grant.lease_until_ms + 45_000);
    *f.peer.services_status.lock().await = StatusCode::OK;
    use cma_auth::auth::SandboxRenewalWake as _;
    store.wake_sandbox_renewals(&sandbox.owner).await.unwrap();
    let grant = CredentialMaintenanceGrant {
        lease_until_ms: store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap()
            + 15_000,
        ..grant
    };
    assert!(store
        .claim_credential_maintenance(&sandbox, &grant)
        .await
        .unwrap());
    let material = controller
        .issue_for_maintenance(
            &custody,
            &sandbox,
            &grant,
            SystemTime::now(),
            tokio::time::Instant::now() + Duration::from_secs(12),
        )
        .await
        .unwrap();
    assert_eq!(
        material.authority.generation,
        sandbox.credential.next_generation().unwrap()
    );
    assert_eq!(material.authority.provider_key_id, "sandbox-renewal-key");
    assert_eq!(material.owner, sandbox.owner);
    let replay = controller
        .issue_for_maintenance(
            &custody,
            &sandbox,
            &grant,
            SystemTime::now(),
            tokio::time::Instant::now() + Duration::from_secs(12),
        )
        .await
        .unwrap();
    assert_eq!(replay.authority, material.authority);
    let mints = f.peer.mints.lock().await;
    assert_eq!(mints.len(), 1);
    assert_eq!(mints[0]["allowed_service_ids"], json!([DRIVE]));
    client.database(&database).drop().await.unwrap();
}
