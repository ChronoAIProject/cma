use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn committed_intent_with_lost_ack_never_dispatches_after_restart() {
    let mut fixture = Fixture::new("mint_intent_lost_ack").await;
    let app = format!("mint-intent-{}", uuid::Uuid::new_v4());
    fixture.use_custody_app(&app).await;
    fixture.commit_failpoint(&app, 100).await;
    let original = fixture.issue(1);
    prepare_only(&mut fixture).await;
    let result = original.await.unwrap().unwrap();
    fixture.clear_failpoint().await;
    assert!(matches!(result, Err(CredentialError::Unavailable(_))));
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 0);
    assert!(fixture
        .custody
        .issuance(&fixture.claim)
        .await
        .unwrap()
        .is_some());
    fixture.takeover().await;
    assert!(matches!(
        fixture.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 0);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn death_during_intent_ack_retains_zero_send_barrier() {
    let mut fixture = Fixture::new("mint_intent_crash").await;
    let app = format!("mint-crash-{}", uuid::Uuid::new_v4());
    fixture.use_custody_app(&app).await;
    fixture.commit_failpoint(&app, 800).await;
    let original = fixture.issue(1);
    prepare_only(&mut fixture).await;
    // The independent observer waits for actual durable intent, not a sleep
    // approximating dispatch. The originating request has no committed receipt.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if fixture
                .custody
                .issuance(&fixture.claim)
                .await
                .unwrap()
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    original.abort();
    assert!(original.await.unwrap_err().is_cancelled());
    fixture.clear_failpoint().await;
    fixture.takeover().await;
    assert!(matches!(
        fixture.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 0);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn lost_result_commit_ack_reconciles_exact_encrypted_material() {
    let mut fixture = Fixture::new("mint_result_lost_ack").await;
    let app = format!("mint-result-{}", uuid::Uuid::new_v4());
    fixture.use_custody_app(&app).await;
    let original = fixture.issue(1);
    let request = fixture.prepare().await;
    let owner_grant = request.headers[axum::http::header::AUTHORIZATION].clone();
    let mint_body: Value = serde_json::from_slice(&request.body).unwrap();
    // Intent has already committed. Only accepted-result storage loses its ACK.
    fixture.commit_failpoint(&app, 100).await;
    let secret = accepted(request);
    let returned = original.await.unwrap().unwrap();
    fixture.clear_failpoint().await;
    let returned = returned.unwrap();
    assert_eq!(returned.value.expose(), secret);
    let stored = fixture
        .custody
        .get(&fixture.claim.id, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.authority, returned.authority);
    assert_eq!(stored.owner, returned.owner);
    assert_eq!(stored.source, returned.source);
    assert_eq!(stored.github_route, returned.github_route);
    assert_eq!(stored.value.expose(), secret);
    fixture.takeover().await;
    assert_eq!(
        fixture
            .issue(1)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .value
            .expose(),
        secret
    );
    assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(
        fixture.peer.count(),
        3,
        "the accepted result never sends DELETE"
    );
    let active = late_mint_cleanup::owner_inventory(
        &mut fixture,
        &owner_grant,
        &[json!({"id": stored.authority.provider_key_id, "name": mint_body["name"], "is_active": true})],
    )
    .await;
    let [key] = active.as_slice() else {
        panic!("the accepted key must still be active");
    };
    assert_eq!(key.id, returned.authority.provider_key_id);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn accepting_mint_retries_only_the_aborted_mongo_transaction() {
    use crate::sandbox::IssuanceState;

    for command in ["update", "commitTransaction"] {
        let mut fixture = Fixture::new("mint_acceptance_known_abort").await;
        let app = format!("mint-acceptance-{}", uuid::Uuid::new_v4());
        fixture.use_custody_app(&app).await;
        let issuing = fixture.issue(1);
        let mint = fixture.prepare().await;
        let mut expected = fixture
            .custody
            .issuance(&fixture.claim)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(expected.state, IssuanceState::Unknown);
        assert!(fixture
            .custody
            .list(&fixture.claim.id)
            .await
            .unwrap()
            .is_empty());
        let sandboxes = fixture
            .client
            .database(&fixture.name)
            .collection::<Document>("sandboxes");
        let sandbox_id = doc! {"_id": fixture.claim.id.as_str()};
        let before = sandboxes
            .find_one(sandbox_id.clone())
            .await
            .unwrap()
            .unwrap();
        let admin = fixture.client.database("admin");
        let failpoint_count = |reply: &Document| {
            reply
                .get_i64("count")
                .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
        };
        let configured = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": {"times": 1},
                "data": {
                    "failCommands": [command],
                    "appName": &app,
                    "errorCode": 112_i32,
                    "errorLabels": ["TransientTransactionError"],
                }
            })
            .await
            .unwrap();
        let secret = accepted(mint);
        let result = issuing.await.unwrap().unwrap();
        let disabled = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(failpoint_count(&disabled), failpoint_count(&configured) + 1);
        let returned = result.unwrap_or_else(|error| panic!("{command} retry failed: {error:?}"));
        assert_eq!(returned.value.expose(), secret);

        let after = sandboxes.find_one(sandbox_id).await.unwrap().unwrap();
        assert_eq!(after.get("op_lease"), before.get("op_lease"));
        let before_fence = before.get_i64("credential_issuance_fence").unwrap();
        assert_eq!(
            after.get_i64("credential_issuance_fence").unwrap(),
            before_fence + 1
        );
        let reopened = super::legacy_admission_tests::independent_custody(&fixture).await;
        expected.state = IssuanceState::Accepted;
        assert_eq!(
            reopened.issuance(&fixture.claim).await.unwrap(),
            Some(expected)
        );
        let stored = reopened.list(&fixture.claim.id).await.unwrap();
        let [stored] = stored.as_slice() else {
            panic!("one credential generation must survive the retry");
        };
        assert_eq!(stored.authority, returned.authority);
        assert_eq!(stored.owner, returned.owner);
        assert_eq!(stored.source, returned.source);
        assert_eq!(stored.github_route, returned.github_route);
        assert_eq!(stored.value.expose(), secret);
        assert_eq!(fixture.peer.count_route("POST", "/api/v1/api-keys"), 1);
        assert_eq!(
            fixture.peer.count(),
            3,
            "acceptance must leave the original key active"
        );
        fixture.cleanup().await;
    }
}

pub(super) async fn prepare_only(fixture: &mut Fixture) {
    let services = fixture.peer.next().await;
    assert_eq!(services.uri.path(), "/api/v1/user-services");
    services.json(json!([{"id":"fixture-service-id","slug":"fixture-service","is_active":true}]));
    let scope = fixture.peer.next().await;
    assert_eq!(scope.uri.path(), "/api/v1/api-keys/scope-plan");
    let body: Value = serde_json::from_slice(&scope.body).unwrap();
    scope.json(crate::auth::keys::scope_plan_fixture(
        fixture.claim.owner.as_str(),
        &body,
        &["fixture-node"],
    ));
}
