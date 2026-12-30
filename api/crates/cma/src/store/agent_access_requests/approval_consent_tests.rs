use super::*;
use cma_auth::auth::owner_renewal_rules::may_renew_approved_scope;
use layer2_core::sandbox::{store::SandboxStore, HierarchyReadStore};
use layer2_core::ServiceId;
use std::collections::BTreeSet;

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
        let applied = store
            .grant_live_access_request_services(leased.lease.as_ref().unwrap())
            .await
            .unwrap();
        store
            .fail_access_request(applied.lease.as_ref().unwrap(), "fixture_complete")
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
        if consent.is_some() {
            let duplicate = transaction!(&*reopened, session, {
                super::record(
                    &reopened,
                    &sandbox,
                    &saved,
                    Some(Some(44_u128.to_be_bytes())),
                    session,
                )
                .await
            });
            assert_eq!(duplicate, Err(AgentAccessError::Conflict));
        }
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

        let unrelated = reopened
            .replace_agent_service_access_with_consent(
                &sandbox.owner,
                &fixture.requester.agent_id,
                vec![ServiceId::new("unrelated-service")],
                sandbox.credential.effective_reaches(),
                &[],
                actual.authority.clone(),
                "unrelated-approval",
                Some(Some(43_u128.to_be_bytes())),
            )
            .await
            .unwrap();
        let claimed_unrelated = reopened
            .claim_access_request("previous-version-worker")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed_unrelated.id, unrelated.id);
        reopened
            .fail_access_request(
                claimed_unrelated.lease.as_ref().unwrap(),
                "fixture_complete",
            )
            .await
            .unwrap();
        let retained = reopened
            .credential_scope_approval(&sandbox)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.provider_consent_id, expected);
        reopened.sandboxes.update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": {"credential_renewal": {
                "key_generation": i64::try_from(sandbox.credential.key_generation).unwrap(),
                "scope_floor": i64::try_from(sandbox.credential.service_access_generation_floor()).unwrap(),
                "failures": 1_i64,
                "notice": true,
                "retry_at_ms": 0_i64,
            }}},
        ).await.unwrap();
        let original = reopened
            .read_sandbox_hierarchy(&sandbox.id)
            .await
            .unwrap()
            .unwrap();
        assert!(original.credential_renewal_requires_approval);
        assert_eq!(
            original.credential_renewal_agent_id,
            Some(fixture.requester.agent_id.clone())
        );
        reopened
            .agents
            .update_one(
                doc! {"_id": fixture.requester.agent_id.as_str()},
                doc! {"$set": {"record.conversation.conversation_id": "new-conversation"}},
            )
            .await
            .unwrap();
        let changed = reopened
            .read_sandbox_hierarchy(&sandbox.id)
            .await
            .unwrap()
            .unwrap();
        assert!(changed.credential_renewal_requires_approval);
        assert_eq!(changed.credential_renewal_agent_id, None);
        client.database(&database).drop().await.unwrap();
    }
}
