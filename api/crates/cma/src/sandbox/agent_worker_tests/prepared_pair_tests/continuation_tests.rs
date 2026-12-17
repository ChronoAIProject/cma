use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_continuation_claims_open_and_preserves_native_conversation() {
    let fixture = PreparedTransferFixture::new().await;
    let receiver = fixture.receiver();
    let command = fixture.command().await;
    let proof = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(receiver.inspections.load(Ordering::SeqCst), 1);
    assert_eq!(receiver.requests.lock().unwrap().len(), 1);
    assert_pending(&fixture, &command).await;
    assert_eq!(
        proof.resources.receipt.conversation_id,
        fixture.result.receipt.conversation_id
    );
    assert_eq!(
        fixture.publish(proof).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &command).await;
    assert_eq!(receiver.requests.lock().unwrap().len(), 1);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_continuation_reinspects_any_changed_parent_before_open() {
    use layer2_core::sandbox::store::SandboxStore;

    let fixture = Arc::new(PreparedTransferFixture::new().await);
    let command = fixture.command().await;
    let receiver = fixture.receiver();
    let (resume, run) = pause_effect(&fixture, &receiver).await;
    let mut parent = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    let revision = parent.revision;
    parent.last_activity_at = layer2_core::now_rfc3339();
    parent.revision += 1;
    fixture.store.save_sandbox(revision, parent).await.unwrap();
    resume.send(()).unwrap();
    let proof = run.await.unwrap().unwrap();
    assert!(!matches!(
        fixture.publish(proof).await,
        Ok(Confirmed::Applied(()) | Confirmed::Replayed(()))
    ));
    assert_pending(&fixture, &command).await;
    let fresh = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(receiver.inspections.load(Ordering::SeqCst), 2);
    let settled = receiver.settled.lock().unwrap().clone().unwrap();
    assert_eq!(fresh.resources.receipt, settled.receipt);
    assert_eq!(
        fixture.publish(fresh).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &command).await;
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_continuation_refuses_changed_runtime_parent_or_replay_authority() {
    use layer2_core::sandbox::store::SandboxStore;

    for change_runtime in [false, true] {
        let fixture = Arc::new(PreparedTransferFixture::new().await);
        let command = fixture.command().await;
        let receiver = fixture.receiver();
        let (resume, run) = pause_effect(&fixture, &receiver).await;
        if change_runtime {
            let mut parent = fixture
                .store
                .get_sandbox(&fixture.parent.id)
                .await
                .unwrap()
                .unwrap();
            let revision = parent.revision;
            parent.runtime.as_mut().unwrap().runtime_id = "replacement-runtime".into();
            parent.revision += 1;
            fixture.store.save_sandbox(revision, parent).await.unwrap();
        } else {
            let mut stale = fixture.operation.lease.clone();
            stale.op_fence += 1;
            write_create_lease(&fixture, &stale).await;
        }
        resume.send(()).unwrap();
        let receipt = run.await.unwrap().unwrap();
        assert!(!matches!(
            fixture.publish(receipt).await,
            Ok(Confirmed::Applied(()) | Confirmed::Replayed(()))
        ));
        assert_pending(&fixture, &command).await;
        assert_eq!(receiver.requests.lock().unwrap().len(), 1);
        fixture.database.clone().drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_continuation_lost_resource_reply_never_opens_and_retry_reinspects() {
    let fixture = PreparedTransferFixture::new().await;
    let command = fixture.command().await;
    let receiver = fixture.receiver();
    receiver.loses_reply.store(true, Ordering::SeqCst);
    assert!(fixture.execute(receiver.clone()).await.is_err());
    assert_pending(&fixture, &command).await;
    let initial = receiver.settled.lock().unwrap().clone().unwrap();
    let proof = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(proof.resources, initial);
    assert_eq!(receiver.inspections.load(Ordering::SeqCst), 2);
    assert_eq!(receiver.requests.lock().unwrap().len(), 2);
    assert_eq!(
        fixture.publish(proof).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &command).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_continuation_retains_open_debt_when_fresh_command_authority_fails() {
    let mut fixture = PreparedTransferFixture::new().await;
    let command = fixture.command().await;
    let receiver = fixture.receiver();
    let proof = fixture.execute(receiver.clone()).await.unwrap();
    let mut expired = fixture.operation.lease.clone();
    expired.lease_until_ms = mongodb::bson::DateTime::now().timestamp_millis() - 1;
    write_create_lease(&fixture, &expired).await;
    assert!(!matches!(
        fixture.publish(proof).await,
        Ok(Confirmed::Applied(()) | Confirmed::Replayed(()))
    ));
    assert_pending(&fixture, &command).await;
    let settled = receiver.settled.lock().unwrap().clone().unwrap();

    take_over(&mut fixture).await;
    let replay = fixture.execute(receiver.clone()).await.unwrap();
    assert_eq!(replay.resources.receipt, settled.receipt);
    assert_eq!(
        fixture.publish(replay).await.unwrap(),
        Confirmed::Applied(())
    );
    assert_published(&fixture, &command).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_continuation_preserves_owner_message_arriving_during_replay() {
    let fixture = Arc::new(PreparedTransferFixture::new().await);
    let input = fixture.command().await;
    let receiver = fixture.receiver();
    let (resume, run) = pause_effect(&fixture, &receiver).await;
    assert_pending(&fixture, &input).await;
    let claimed = fixture
        .store
        .read_rollback_startup(&fixture.parent)
        .await
        .unwrap();
    let command = claimed.receipt.unwrap();
    assert_eq!(
        input.get_str("_id").unwrap(),
        command.envelope.command_id.as_str()
    );
    resume.send(()).unwrap();
    let receipt = run.await.unwrap().unwrap();
    assert_eq!(
        fixture.publish(receipt).await.unwrap(),
        Confirmed::Applied(())
    );
    let published = assert_published(&fixture, &input).await;
    assert_eq!(
        published.get_i64("startup_release_fence").unwrap(),
        i64::try_from(claimed.lease.op_fence).unwrap()
    );
    assert_eq!(fixture.command().await, published);
    assert_eq!(receiver.requests.lock().unwrap().len(), 1);
    fixture.database.clone().drop().await.unwrap();
}
