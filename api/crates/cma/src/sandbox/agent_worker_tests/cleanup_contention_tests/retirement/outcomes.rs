use super::*;
use crate::store::agent_ownership::MongoAgentOwnership;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, OwnershipStore};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn retired_cleanup_claim_carries_the_exact_active_proof() {
    let fixture = Fixture::new(true).await;
    assert_eq!(fixture.delete("proof-delete").await, StatusCode::ACCEPTED);
    let store = fixture
        .store()
        .clone()
        .with_prepared_active_proof_for_test(&fixture.agent.id)
        .await;
    let owner = fixture.owner().await;
    let claim = fixture.claim(&store, &owner).await;
    let before_logs = fixture.logs().await;
    let proofs = fixture
        .admin
        .collection::<Document>("agent_log_active_proofs_v1");
    let filter = doc! {"_id": fixture.agent.id.as_str()};
    let before = proofs.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        fixture.retry(&store, &owner, &claim).await,
        Ok(TransitionOutcome::Applied)
    );
    let retry = fixture.stored().await;
    let carried = proofs.find_one(filter).await.unwrap().unwrap();
    assert_eq!(retry.operation_lease(), claim.operation_lease());
    assert_eq!(
        carried.get_i64("agent_revision").unwrap() as u64,
        retry.revision
    );
    assert_eq!(
        before.get_document("head").unwrap(),
        carried.get_document("head").unwrap()
    );
    assert_eq!(before.get("leaves"), carried.get("leaves"));
    assert_ne!(before.get("proof_sha256"), carried.get("proof_sha256"));
    assert_eq!(fixture.logs().await, before_logs);
    fixture.seal().await.unwrap();
    fixture.assert_terminal(&claim).await;
    fixture.admin.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn retired_cleanup_reconciles_a_lost_mongo_commit_and_retains_an_unproved_claim() {
    for (segmented, committed) in [(false, true), (true, true), (false, false), (true, false)] {
        let fixture = Fixture::new(segmented).await;
        assert_eq!(
            fixture.delete("original-delete").await,
            StatusCode::ACCEPTED
        );
        let owner = fixture.owner().await;
        let claim = fixture.claim(fixture.store(), &owner).await;
        let logs = fixture.logs().await;
        let original_tree = fixture
            .store()
            .get_worktree(&claim.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let commands = fixture.scoped.harness.backend.requests().await;
        let mut fault = doc! {"failCommands": ["commitTransaction"]};
        if committed {
            fault.insert(
                "writeConcernError",
                doc! {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic lost cleanup acknowledgement",
                },
            );
        } else {
            fault.insert("errorCode", 50_i32);
            fault.insert("errorLabels", vec!["UnknownTransactionCommitResult"]);
        }
        fixture.fail(20, fault).await;
        let result = fixture.seal().await;
        fixture.clear_fault().await;
        if committed {
            let receipt = result.unwrap();
            fixture.assert_terminal(&claim).await;
            let replayed = fixture.seal().await.unwrap();
            assert_eq!(replayed.receipt(), receipt.receipt());
            assert_eq!(
                replayed,
                RetirementOutcome::Replayed(receipt.receipt().clone())
            );
            fixture.assert_terminal(&claim).await;
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
            assert_eq!(fixture.stored().await, claim);
            assert_eq!(fixture.logs().await, logs);
            assert_eq!(
                fixture
                    .store()
                    .get_worktree(&claim.worktree_id)
                    .await
                    .unwrap()
                    .unwrap(),
                original_tree,
            );
            let session = fixture.commit_session.lock().unwrap().take().unwrap();
            fixture
                .admin
                .client()
                .database("admin")
                .run_command(doc! {"killSessions": [session]})
                .await
                .unwrap();
            fixture.seal().await.unwrap();
            fixture.assert_terminal(&claim).await;
        }
        assert_eq!(fixture.scoped.harness.backend.requests().await, commands);
        assert!(fixture.logs().await.starts_with(&logs));
        fixture.admin.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn retired_cleanup_retry_cannot_release_a_successor_epoch() {
    let fixture = Fixture::new(false).await;
    assert_eq!(
        fixture.delete("original-delete").await,
        StatusCode::ACCEPTED
    );
    let old = fixture.owner().await;
    let claim = fixture.claim(fixture.store(), &old).await;
    let owners = Arc::new(
        MongoAgentOwnership::open(fixture.admin.client(), fixture.admin.name())
            .await
            .unwrap(),
    );
    owners.heartbeat(MEMBER, true).await.unwrap();
    owners.release(&old.token).await.unwrap();
    let successor_member = "replacement";
    let next = OwnershipCoordinator::register(
        owners,
        Member {
            instance_id: successor_member.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 16,
        },
    )
    .await
    .unwrap();
    let authority = next.acquire(&claim.id).await.unwrap().unwrap();
    assert!(authority.token.epoch > old.token.epoch);

    // The persisted Agent lease still matches. Only the ownership epoch rejects this write.
    assert!(matches!(
        fixture.retry(fixture.store(), &old, &claim).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(fixture.stored().await, claim);
    let new_store = fixture
        .store()
        .clone()
        .enable_agent_ownership(successor_member.into())
        .await
        .unwrap();
    let successor = fixture.claim(&new_store, &authority).await;
    assert!(successor.operation_fence() > claim.operation_fence());
    let old_lease = claim.operation_lease().unwrap();
    let new_lease = successor.operation_lease().unwrap();
    assert_eq!(old_lease.op_id, new_lease.op_id);
    assert_eq!(old_lease.originating_fence(), new_lease.originating_fence());
    assert!(matches!(
        fixture.retry(fixture.store(), &old, &claim).await,
        Err(SandboxStoreError::Conflict) | Ok(TransitionOutcome::StaleFence),
    ));
    assert_eq!(fixture.stored().await, successor);
    fixture.seal().await.unwrap();
    fixture.assert_terminal(&successor).await;
    fixture.admin.drop().await.unwrap();
}
