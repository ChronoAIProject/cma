use crate::store::outbox_debts::DebtOriginExt as _;
use super::*;
use crate::store::{
    outbox_debts::{
        DebtResource, DebtWriter, Origin, PoolClaimCleanupPayload, PreparedMintIdentity,
    },
    sandbox_mongo::start_transaction,
    sandbox_mongo_integration_tests::native_home_fixture::native_home,
    warm_pools_v2::{
        adapter_contract::DetachedHomeAuthority, detached_home::DETACHED_AUTHORITY,
        layer3_bridge::normalize_k8s_claim_name,
    },
};
use layer2_core::{
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{operator_retirement_operation_id, SandboxTransactionStore},
    },
    DeterministicKeyTree,
};
use mongodb::bson::{doc, serialize_to_document, DateTime, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn operator_seals_fenced_creates_with_original_storage_and_credential_custody() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = store
        .enable_agent_ownership("retire-manager".into())
        .await
        .unwrap();
    let rows = database.collection::<Document>("sandboxes");
    let debts = database.collection::<Document>("outbox_debts");
    let writer = store.outbox_debts();
    for (revision, takeovers, prepared) in [
        (3_i64, 0, false),
        (4, 1, false),
        (4, 3, true),
        (4, 2_048, true),
    ] {
        let id = format!("sbx_rollback_{takeovers}");
        let mut parent = sandbox(&id, "owner", &id, SandboxStatus::Provisioning, "v1");
        parent.runtime = None;
        let now = DateTime::now().timestamp_millis();
        let mut lease = ActiveOpLease::successor(
            None,
            format!("create-{id}"),
            MajorOpKind::ProvisionSandbox,
            "creator".into(),
            now,
        )
        .unwrap();
        parent.hydrate_operation_lease(Some(lease.clone()));
        store.create_sandbox(parent.clone()).await.unwrap();
        let child = agent(&parent, &format!("agt_{takeovers}"), AgentStatus::Starting);
        if revision == 4 {
            store.create_agent(child.clone()).await.unwrap();
        }
        let key = doc! {"_id":&id};
        rows.update_one(
            key.clone(),
            doc! {"$set":{"op_lease":serialize_to_document(&lease).unwrap()}},
        )
        .await
        .unwrap();
        let mut home = native_home(&parent.id);
        home.native_pool = None;
        home.receipt
            .as_mut()
            .unwrap()
            .native_authority
            .as_mut()
            .unwrap()
            .claim
            .name = normalize_k8s_claim_name(&format!("claim-{takeovers}"));
        let attachment = home.attachment().unwrap();
        let native = attachment.receipt.native_authority.as_deref().unwrap();
        let detached = DetachedHomeAuthority {
            claim_name: native.claim.name.clone(),
            claim_uid: native.claim.uid.clone(),
            sandbox_name: native.claim.sandbox_name.clone().unwrap(),
            sandbox_uid: native.sandbox_uid.clone(),
            pvc_name: attachment.receipt.storage_reference.clone(),
            pvc_uid: native.pvc_uid.clone(),
            pool_id: native.claim.request.pool.config_sha256.clone(),
            image: native.claim.request.pool.spec.image.uri.clone(),
            home_attachment: attachment.clone(),
            home_receipt: attachment.receipt.clone(),
        };
        let original = Origin {
            resource: DebtResource::Sandbox(parent.id.clone()),
            sandbox_id: parent.id.clone(),
            owner_id: parent.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            write_fence: lease.op_fence,
        };
        let payload = PoolClaimCleanupPayload {
            claim_key: original.key_tree().pool_claim_lease_key().to_string(),
            pool_id: detached.pool_id.clone(),
            claim_name: detached.claim_name.clone(),
            sandbox_id: id.clone(),
            is_prepared_refill: false,
            claim_uid: None,
            last_known_sandbox_name: None,
            last_known_sandbox_uid: None,
            last_known_pvc_uid: None,
        };
        let mut tx = database.client().start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        let guard = writer
            .put_guard(
                &mut tx,
                &original,
                &original.key_tree().credential_issuance_key(),
                now,
            )
            .await
            .unwrap();
        if prepared {
            writer
                .record_mint_dispatch_intent(
                    &mut tx,
                    &guard,
                    &PreparedMintIdentity {
                        provider_identity: "fixture-provider".into(),
                        request_digest: "a".repeat(64),
                    },
                )
                .await
                .unwrap();
        }
        let (pool_key, _) = writer
            .insert_pool_claim_guard(&mut tx, &original, &payload, now)
            .await
            .unwrap();
        writer
            .settle_pool_claim_guard_on_adopt(&mut tx, &pool_key, now)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();

        lease.phase = OpExecPhase::FencingRollback;
        for n in 0..takeovers {
            lease = lease.take_over(format!("successor-{n}"), now).unwrap();
        }
        let runtime = RuntimeBinding {
            runtime_id: format!(
                "agent-sandbox:{}:{}",
                detached.sandbox_name, detached.sandbox_uid
            ),
            boot_id: Some("a".repeat(32)),
            runtime_version: detached.image.clone(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        };
        rows.update_one(
            key.clone(),
            doc! {"$set":{
                "revision":revision,"record.revision":revision,
                "op_lease":serialize_to_document(&lease).unwrap(),
                "op_rollback_cause":"deadline",
                DETACHED_AUTHORITY:serialize_to_document(&detached).unwrap(),
                "record.lifecycle.home":serialize_to_document(&home).unwrap(),
                "record.runtime":serialize_to_document(&runtime).unwrap(),
                "runtime_version":&runtime.runtime_version,
                "op_create_allocation_dispatch":{
                    "op_id":&lease.op_id,"origin_fence":1_i64,
                    "runtime_generation":1_i64,
                    "allocation_id": DeterministicKeyTree::runtime_allocation_name(&id),
                },
            }},
        )
        .await
        .unwrap();
        let expected = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let at = layer2_core::now_rfc3339();
        let before = rows.find_one(key.clone()).await.unwrap().unwrap();
        let mut stale = expected.clone();
        stale.revision -= 1;
        assert!(matches!(
            store.admit_operator_retirement(&stale, &at).await,
            Err(SandboxStoreError::Conflict)
        ));
        stale = expected.clone();
        stale.owner = SubjectId("other".into());
        assert!(matches!(
            store.admit_operator_retirement(&stale, &at).await,
            Err(SandboxStoreError::NotFound)
        ));
        assert_eq!(rows.find_one(key.clone()).await.unwrap().unwrap(), before);
        rows.update_one(
            key.clone(),
            doc! {"$set":{"warm_pool_v2_detached_authority.pvc_uid":"replacement"}},
        )
        .await
        .unwrap();
        assert!(matches!(
            store.admit_operator_retirement(&expected, &at).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        rows.replace_one(key.clone(), before).await.unwrap();
        let cleanup = doc! {"sandbox_id":&id,"kind":"home_storage_release"};
        assert_eq!(debts.count_documents(cleanup.clone()).await.unwrap(), 0);
        let accepted = store
            .admit_operator_retirement(&expected, &at)
            .await
            .unwrap();
        assert_eq!(accepted.status, SandboxStatus::Retiring);
        assert_eq!(accepted.revision, expected.revision + 1);
        assert_eq!(accepted.lifecycle.home, expected.lifecycle.home);
        let successor = accepted.operation_lease().unwrap();
        assert_eq!(successor.op_id, operator_retirement_operation_id(&expected));
        assert_eq!(successor.op_fence, lease.op_fence + 1);
        assert!(rows
            .find_one(key)
            .await
            .unwrap()
            .unwrap()
            .get_document("retirement_seal")
            .unwrap()
            .contains_key("receipt"));
        if revision == 4 {
            assert_eq!(
                store.get_agent(&child.id).await.unwrap().unwrap().status,
                AgentStatus::Deleted
            );
        }
        let replay = StoredSandboxRetirement::new(Arc::new(store.clone()))
            .retire(&parent.id, at, None)
            .await
            .unwrap();
        assert!(!replay.changed);
        assert_eq!(debts.count_documents(cleanup.clone()).await.unwrap(), 1);
        let debt = debts.find_one(cleanup).await.unwrap().unwrap();
        let target = debt.get_document("payload").unwrap();
        assert_eq!(
            target.get_str("allocation_uid").unwrap(),
            detached.sandbox_uid
        );
        assert_eq!(
            target.get_document("receipt").unwrap(),
            &serialize_to_document(&attachment.receipt).unwrap()
        );
        let mint = debts
            .find_one(doc! {"_id":guard.debt_key})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mint.get_str("status").unwrap(), "settled");
        let resolution = mint.get_document("guard_resolution").unwrap();
        assert_eq!(
            resolution.get_str("kind").unwrap(),
            if prepared {
                "transferred_to"
            } else {
                "dispatch_never_reserved"
            }
        );
        assert_eq!(
            debts
                .count_documents(
                    doc! {"sandbox_id":&id,"kind":"credential_revoke","status":"pending"}
                )
                .await
                .unwrap(),
            u64::from(prepared)
        );
    }
    database.drop().await.unwrap();
}
