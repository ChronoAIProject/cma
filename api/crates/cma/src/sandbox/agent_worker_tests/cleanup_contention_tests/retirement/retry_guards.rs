use super::*;
use crate::store::{agent_capacity_fixture_fingerprint, fill_agent_capacity_fixture};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn cleanup_retry_at_capacity_preserves_the_delete_reserve() {
    let fixture = Fixture::new(false).await;
    let full = fill_agent_capacity_fixture(fixture.store(), fixture.agent.clone(), false).await;
    let through = full.conversation.last_seq;
    let prefix = agent_capacity_fixture_fingerprint(fixture.store(), &full.id, through).await;
    assert_eq!(
        fixture.delete("original-delete").await,
        StatusCode::ACCEPTED
    );
    let owner = fixture.owner().await;
    let claim = fixture.claim(fixture.store(), &owner).await;
    let requests = fixture.scoped.harness.backend.requests().await;
    assert_eq!(
        fixture.retry(fixture.store(), &owner, &claim).await,
        Ok(TransitionOutcome::Applied),
    );

    let retry = fixture.stored().await;
    assert_eq!(retry.operation_lease(), claim.operation_lease());
    assert_eq!(retry.work.attempts, 1);
    assert_eq!(retry.conversation.last_seq, through);
    assert!(retry.work.ready_at > claim.work.ready_at);
    fixture.seal().await.unwrap();
    fixture.assert_terminal(&claim).await;
    assert_eq!(fixture.scoped.harness.backend.requests().await, requests);
    assert_eq!(
        agent_capacity_fixture_fingerprint(fixture.store(), &full.id, through).await,
        prefix,
    );
    fixture.admin.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn cleanup_retry_cannot_commit_after_its_original_lease_expires() {
    for segmented in [false, true] {
        let fixture = Fixture::new(segmented).await;
        assert_eq!(
            fixture.delete("original-delete").await,
            StatusCode::ACCEPTED
        );
        let owner = fixture.owner().await;
        let claim = fixture.claim(fixture.store(), &owner).await;
        assert_expired_retry_is_fenced(&fixture, &owner, shorten_lease(&fixture, claim).await)
            .await;
        fixture.admin.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn cleanup_retry_uses_the_stored_expiry_when_the_preflight_is_stale() {
    let fixture = Fixture::new(false).await;
    assert_eq!(
        fixture.delete("original-delete").await,
        StatusCode::ACCEPTED
    );
    let owner = fixture.owner().await;
    let claim = fixture.claim(fixture.store(), &owner).await;
    let claim = shorten_lease(&fixture, claim).await;
    let prefix = fixture.logs().await;
    wait_for_lease_expiry(&claim).await;
    assert_eq!(
        fixture.retry(fixture.store(), &owner, &claim).await,
        Ok(TransitionOutcome::Superseded),
    );
    assert_eq!(fixture.stored().await, claim);
    assert_eq!(fixture.logs().await, prefix);
    fixture.seal().await.unwrap();
    fixture.assert_terminal(&claim).await;
    fixture.admin.drop().await.unwrap();
}

async fn shorten_lease(fixture: &Fixture, mut claim: Agent) -> Agent {
    let mut lease = claim.operation_lease().unwrap().clone();
    lease.lease_until_ms = DateTime::now().timestamp_millis() + 2_000;
    let updated = fixture
        .admin
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": claim.id.as_str(), "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": lease.op_fence as i64},
            doc! {"$set": {"op_lease.lease_until_ms": lease.lease_until_ms}},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    claim.hydrate_operation_lease(Some(lease));
    claim
}

async fn wait_for_lease_expiry(claim: &Agent) {
    let expiry = claim.operation_lease().unwrap().lease_until_ms;
    let remaining = expiry.saturating_sub(DateTime::now().timestamp_millis());
    tokio::time::sleep(Duration::from_millis(
        u64::try_from(remaining).unwrap_or(0) + 50,
    ))
    .await;
}

async fn assert_expired_retry_is_fenced(fixture: &Fixture, owner: &Arc<Authority>, claim: Agent) {
    let prefix = fixture.logs().await;
    let (entered, publishing) = tokio::sync::oneshot::channel();
    let (resume, release) = std::sync::mpsc::channel();
    *fixture.commit_session.lock().unwrap() = None;
    *fixture.publication_barrier.lock().unwrap() = Some((entered, release));
    let (result, ()) = tokio::join!(fixture.retry(fixture.store(), owner, &claim), async {
        tokio::time::timeout(Duration::from_secs(3), publishing)
            .await
            .unwrap()
            .unwrap();
        wait_for_lease_expiry(&claim).await;
        resume.send(()).unwrap();
    },);
    assert_eq!(result, Ok(TransitionOutcome::Superseded));
    assert!(fixture.commit_session.lock().unwrap().is_none());
    assert_eq!(fixture.stored().await, claim);
    assert_eq!(fixture.logs().await, prefix);
    fixture.seal().await.unwrap();
    fixture.assert_terminal(&claim).await;
}
