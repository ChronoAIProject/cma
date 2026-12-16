use super::*;
use layer2_core::sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

#[derive(Default)]
struct Checks {
    actor: AtomicUsize,
    connections: AtomicUsize,
    entered: Notify,
    resume: Notify,
}

#[async_trait::async_trait]
impl SandboxControlAuthorizer for Checks {
    async fn authorize_sandbox_control(
        &self,
        access: &ResourceAccessService,
        record: &SandboxControlRecord,
    ) -> Result<Arc<SandboxControlAuthorization>, ResourceCommandAuthorizationError> {
        self.actor.fetch_add(1, Ordering::SeqCst);
        Custody.authorize_sandbox_control(access, record).await
    }
}

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for Checks {
    async fn check(&self, _: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        if self.connections.fetch_add(1, Ordering::SeqCst) == 0 {
            self.entered.notify_one();
            self.resume.notified().await;
            return Err(SandboxCredentialPrerequisiteError::Unavailable(
                "fixture".into(),
            ));
        }
        Err(SandboxCredentialPrerequisiteError::SetupRequired)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn five_workers_share_one_revive_preparation_and_retry_with_fresh_authority() {
    let (client, name) = database("control_checks").await;
    let f = Fixture::new(&client, &name).await;
    let queued = f
        .service
        .admit(
            &context("owner"),
            "fixture",
            SandboxControlSubmission {
                sandbox_id: f.parent.id.clone(),
                command: SandboxControl::Revive,
                expected_revision: f.parent.revision,
                idempotency_key: "check-revive".into(),
            },
        )
        .await
        .unwrap();
    let id = &queued.envelope.command_id;
    let peer = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let checks = Arc::new(Checks::default());
    let worker =
        |store| SandboxControlWorker::new(store, f.access.clone(), checks.clone(), checks.clone());
    let first = worker(f.store.clone());
    let task = tokio::spawn({
        let id = id.clone();
        async move { first.run_one(&id).await }
    });
    tokio::time::timeout(Duration::from_secs(5), checks.entered.notified())
        .await
        .unwrap();
    assert!(peer
        .queued_sandbox_controls(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(peer.sandbox_control(id).await.unwrap().unwrap(), queued);
    // Simulate four schedulers that had already read this command.
    let others = (0..4).map(|_| worker(peer.clone())).collect::<Vec<_>>();
    for result in futures_util::future::join_all(others.iter().map(|other| other.run_one(id))).await
    {
        result.unwrap();
    }
    assert_eq!(checks.actor.load(Ordering::SeqCst), 1);
    assert_eq!(checks.connections.load(Ordering::SeqCst), 1);
    checks.resume.notify_one();
    assert_eq!(task.await.unwrap(), Err(SandboxControlError::Unavailable));
    assert_eq!(checks.actor.load(Ordering::SeqCst), 2);
    assert_eq!(peer.sandbox_control(id).await.unwrap().unwrap(), queued);
    others[0].run_one(id).await.unwrap();
    assert_eq!(checks.actor.load(Ordering::SeqCst), 4);
    assert_eq!(checks.connections.load(Ordering::SeqCst), 2);
    let settled = peer.sandbox_control(id).await.unwrap().unwrap();
    assert_eq!(settled.queue_deadline, queued.queue_deadline);
    assert!(matches!(
        settled.status,
        SandboxControlStatus::Rejected {
            reason: SandboxControlFailure::CredentialSetupRequired,
            ..
        }
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn expired_preparer_cannot_renew_release_apply_or_reject_a_successor() {
    let (client, name) = database("control_takeover").await;
    let f = Fixture::new(&client, &name).await;
    let queued = f.admit("takeover").await.unwrap();
    let id = &queued.envelope.command_id;
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let proof = f.proof(&queued, MAX_MEMBERSHIP_AGE).await;
    assert_eq!(
        f.store
            .claim_sandbox_control(id, "first")
            .await
            .unwrap()
            .as_ref(),
        Some(&queued)
    );
    f.store.renew_sandbox_control(id, "first").await.unwrap();
    assert_eq!(f.admit("takeover").await.unwrap(), queued);
    let row = doc! { "_id": id.as_str() };
    f.store
        .sandbox_controls
        .update_one(
            row.clone(),
            doc! { "$set": { "preparation.until": mongodb::bson::DateTime::from_millis(0) } },
        )
        .await
        .unwrap();
    assert_eq!(
        f.store.renew_sandbox_control(id, "first").await,
        Err(SandboxControlError::Conflict)
    );
    assert_eq!(
        peer.queued_sandbox_controls(&PageRequest::default())
            .await
            .unwrap()
            .items,
        vec![queued.clone()]
    );
    assert_eq!(
        peer.claim_sandbox_control(id, "second")
            .await
            .unwrap()
            .as_ref(),
        Some(&queued)
    );
    f.store.release_sandbox_control(id, "first").await.unwrap();
    for attempt in [None, Some("first")] {
        for decision in [
            SandboxControlDecision::Apply(proof.clone()),
            SandboxControlDecision::Reject(SandboxControlFailure::AuthorityRevoked),
        ] {
            assert_eq!(
                f.store
                    .finish_sandbox_control(&queued, attempt, decision)
                    .await,
                Err(SandboxControlError::Conflict)
            );
        }
    }
    let fresh = f.proof(&queued, MAX_MEMBERSHIP_AGE).await;
    let applied = peer
        .finish_sandbox_control(
            &queued,
            Some("second"),
            SandboxControlDecision::Apply(fresh),
        )
        .await
        .unwrap();
    assert!(matches!(
        applied.status,
        SandboxControlStatus::Applied { .. }
    ));
    assert_eq!(applied.queue_deadline, queued.queue_deadline);
    assert!(!peer
        .sandbox_controls
        .find_one(row)
        .await
        .unwrap()
        .unwrap()
        .contains_key("preparation"));
    assert!(f
        .store
        .claim_sandbox_control(id, "third")
        .await
        .unwrap()
        .is_none());
    client.database(&name).drop().await.unwrap();
}
