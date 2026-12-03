use super::*;
use crate::auth::persistence::SecretValue;
use crate::sandbox::native_retire::{original_native_runtime_id, RetireRequest, RetirementOutcome};
use crate::sandbox::{CredentialIssuance, CredentialMaterial, IssuanceIdentity, IssuanceState};
use crate::store::agent_receiver_pause::pause_receipt_sha256;
use crate::store::outbox_debts::{decode_sealed_credential_authority, CredentialTarget};
use crate::store::sandbox_mongo_integration_tests::released_runtime_revival_tests::retained_sandbox;
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::RetirementAuthorityVersion;
use layer3_adapter::owner_protocol::ReceiverPauseLookup;
use layer3_adapter::RuntimeHandle;
use mongodb::bson::DateTime;
use sha2::{Digest, Sha256};

const PROVIDER_IDENTITY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ordinary_retire_preserves_only_the_committed_pause_predecessor() {
    let (client, name) = database("pause_receiver_retire").await;
    let database = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let custody = MongoSandboxCredentialStore::open_maintenance_fixture(&client, &name).await;
    for (suffix, same_predecessor) in [("pause-terminal", true), ("unrelated-terminal", false)] {
        let mut active = retained_sandbox(&format!("sbx_lifecycle_{suffix}"));
        let runtime_id =
            original_native_runtime_id(active.lifecycle.home.as_deref().unwrap()).unwrap();
        active.runtime.as_mut().unwrap().runtime_id = runtime_id;
        store.create_sandbox(active.clone()).await.unwrap();
        let key = active.credential.current.as_ref().unwrap();
        let grant = RetirementAuthorityVersion {
            grant: [37; 16],
            scope: Sha256::digest(b"cma-retirement-service-scope-v1").into(),
            granted_at_ms: DateTime::now().timestamp_millis().try_into().unwrap(),
            token_generation: Some(1),
        };
        let issuance = CredentialIssuance {
            operation_id: format!("mint_{}", uuid::Uuid::new_v4().simple()),
            sandbox_id: active.id.clone(),
            owner: active.owner.clone(),
            generation: key.generation,
            identity: IssuanceIdentity::Prepared {
                provider_identity: PROVIDER_IDENTITY.into(),
                request_digest: "b".repeat(64),
            },
            owner_authority: Some(grant),
            original_holder: "fixture-original-issuer".into(),
            original_fence: 1,
            created_at: key.issued_at.clone(),
            next_check_at: key.issued_at.clone(),
            state: IssuanceState::Accepted,
        };
        let mut issuance_session = client.start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut issuance_session)
            .await
            .unwrap();
        crate::store::work_schema::floor::retain(&store, &mut issuance_session)
            .await
            .unwrap();
        database
            .collection::<Document>("sandbox_credential_issuance")
            .insert_one(doc! {
                "_id": active.id.as_str(),
                "document_schema_version": 1_i64,
                "record": mongodb::bson::serialize_to_document(&issuance).unwrap(),
            })
            .session(&mut issuance_session)
            .await
            .unwrap();
        store
            .sandboxes
            .update_one(
                doc! { "_id": active.id.as_str() },
                doc! { "$set": { "credential_issuance_fence": 1_i64 } },
            )
            .session(&mut issuance_session)
            .await
            .unwrap();
        assert!(matches!(
            commit_transaction(&mut issuance_session).await,
            CommitOutcome::Committed
        ));
        custody
            .seed_managed_material_fixture(&CredentialMaterial {
                source: active.credential.source.clone(),
                github_route: None,
                sandbox_id: active.id.clone(),
                owner: active.owner.clone(),
                authority: key.clone(),
                value: SecretValue::new("synthetic-pause-retire-fixture".into()),
            })
            .await;
        let mut session = client.start_session().await.unwrap();
        let pause_id = format!("fixture-{suffix}");
        let (session, pausing, lease) = stage_pause(&store, &mut session, &active, &pause_id, NOW)
            .await
            .unwrap();
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        let ctx = pause_context(&pausing, lease.clone());
        let runtime = pausing.runtime.as_ref().unwrap();
        let handle = RuntimeHandle::new(runtime.runtime_id.clone());
        let digest = pause_receipt_sha256(
            runtime,
            &pausing.retained_home_recovery().unwrap().home_identity,
        )
        .unwrap();
        assert_eq!(
            publish_pause(&store, &ctx, &pausing, &digest)
                .await
                .unwrap(),
            Confirmed::Applied(()),
        );
        assert_eq!(
            store
                .committed_pause_generation(active.id.as_str(), &handle)
                .await
                .unwrap(),
            Some(ctx.runtime_generation),
        );

        let filter = doc! { "_id": active.id.as_str() };
        if !same_predecessor {
            store
                .sandboxes
                .update_one(
                    filter.clone(),
                    doc! { "$set": { "op_terminal_result.op_fence": 0_i64 } },
                )
                .await
                .unwrap();
        }
        let request = RetireRequest {
            sandbox_id: &active.id,
            owner: &active.owner,
            op_id: "fixture-ordinary-delete",
            member: "fixture-deleter",
            now_ms: DateTime::now().timestamp_millis(),
        };
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap()
        else {
            panic!("expected ordinary Retire to seal");
        };
        assert_eq!(receipt.op_fence, lease.op_fence + 1);
        let debt = database
            .collection::<Document>("outbox_debts")
            .find_one(doc! {
                "sandbox_id": active.id.as_str(),
                "op_fence": i64::try_from(receipt.op_fence).unwrap(),
                "kind": "credential_revoke",
            })
            .await
            .unwrap()
            .unwrap();
        let authority = decode_sealed_credential_authority(&debt).unwrap().unwrap();
        let target = CredentialTarget::Key {
            provider_identity: PROVIDER_IDENTITY.into(),
            provider_key_id: key.provider_key_id.clone(),
        };
        let key_debt = authority
            .targets
            .iter()
            .find(|entry| entry.target == target)
            .unwrap();
        assert_eq!(key_debt.original_grant, Some(grant));
        let original_issuance = key_debt.issuance.as_ref().unwrap();
        assert_eq!(original_issuance.mint_op_id, issuance.operation_id);
        assert_eq!(original_issuance.generation, key.generation);
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        assert_eq!(
            reopened
                .committed_pause_generation(active.id.as_str(), &handle)
                .await
                .unwrap(),
            same_predecessor.then_some(ctx.runtime_generation),
        );
        let row = reopened
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("retirement_preemption"));
        let seal = row.get_document("retirement_seal").unwrap();
        if same_predecessor {
            let proof = seal.get_document("preceding_pause").unwrap();
            assert_eq!(proof.get_str("pause_op_id").unwrap(), lease.op_id);
            assert_eq!(proof.get_str("retire_op_id").unwrap(), receipt.op_id);
            reopened.sandboxes.update_one(
                filter,
                doc! { "$set": { "retirement_seal.preceding_pause.retire_op_id": "another-retire" } },
            ).await.unwrap();
            assert_eq!(
                reopened
                    .committed_pause_generation(active.id.as_str(), &handle)
                    .await
                    .unwrap(),
                None,
            );
        } else {
            assert!(!seal.contains_key("preceding_pause"));
        }
    }
    database.drop().await.unwrap();
}
