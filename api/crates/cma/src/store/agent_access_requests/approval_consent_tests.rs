use super::*;
use cma_auth::auth::owner_renewal_rules::may_renew_approved_scope;
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::ServiceId;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_approval_consent_survives_a_previous_version_claim() {
    let recorded = 42_u128.to_be_bytes();
    for (consent, expected, permitted) in [
        (Some(Some(recorded)), Some(Some(recorded)), true),
        (Some(None), Some(None), false),
        (None, None, false),
    ] {
        let (client, database, store, fixture) =
            super::super::tests::approved_scoped_fixture().await;
        store
            .fail_access_request(fixture.lease.as_ref().unwrap(), "fixture_complete")
            .await
            .unwrap();
        let before = store
            .get_sandbox(&fixture.requester.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let saved = store
            .replace_agent_service_access_with_consent(
                &before.owner,
                &fixture.requester.agent_id,
                vec![ServiceId::new("approved-service")],
                before.credential.effective_reaches(),
                &[],
                AgentAuthorizationRevision {
                    authority_id: format!("owner-api:{}:100", "a".repeat(64)),
                    policy_revision: 1,
                    grant_revision: None,
                    replay_principal: None,
                },
                "mixed-version-approval",
                consent,
            )
            .await
            .unwrap();

        // The claim and its full request replacement are unchanged from the
        // previous version. Only the parent retains provider consent evidence.
        let leased = store
            .claim_access_request("previous-version-worker")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(leased.id, saved.id);
        let row = store
            .agent_access_requests
            .find_one(doc! {"_id": &saved.id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            BTreeSet::from(["_id", "document_schema_version", "record"])
        );
        store
            .grant_live_access_request_services(leased.lease.as_ref().unwrap())
            .await
            .unwrap();

        let sandbox = store.get_sandbox(&before.id).await.unwrap().unwrap();
        let reopened = MongoSandboxStore::open(&client, &database).await.unwrap();
        assert!(matches!(
            reopened.credential_scope_approval(&before).await,
            Err(AgentAccessError::Unavailable)
        ));
        let actual = reopened
            .credential_scope_approval(&sandbox)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actual.provider_consent_id, expected);
        let recorded = actual
            .provider_consent_id
            .map(|id| id.map(u128::from_be_bytes));
        assert_eq!(
            may_renew_approved_scope(1_800_000, true, None, recorded, Some((42, 1_800_001))),
            permitted
        );
        assert_eq!(
            may_renew_approved_scope(1_800_000, true, None, recorded, Some((42, 1))),
            expected != Some(None)
        );
        client.database(&database).drop().await.unwrap();
    }
}
