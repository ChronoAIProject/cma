use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_batch_uses_only_freshly_advertised_capability_and_keeps_both_receipts() {
    for supported in [false, true] {
        let fixture = PreparedTransferFixture::new().await;
        let original = fixture.command().await;
        let receiver = fixture.receiver();
        receiver
            .refuses_transfer
            .store(!supported, Ordering::SeqCst);
        let outcome = fixture.execute(receiver.clone()).await;
        assert_eq!(receiver.inspections.load(Ordering::SeqCst), 1);
        assert_eq!(receiver.requests.lock().unwrap().len(), 1);
        assert_pending(&fixture, &original).await;
        if supported {
            let proof = outcome.unwrap();
            assert_eq!(
                proof.resources.receipt.resources,
                fixture.result.receipt.resources
            );
            assert_eq!(
                proof.resources.receipt.conversation_id,
                fixture.result.receipt.conversation_id
            );
            assert_eq!(
                fixture.publish(proof).await.unwrap(),
                Confirmed::Applied(())
            );
            assert_published(&fixture, &original).await;
        } else {
            assert!(outcome.is_err());
            assert!(receiver.settled.lock().unwrap().is_none());
            assert_pending(&fixture, &original).await;
        }
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_batch_lost_reply_keeps_debts_without_fallback_and_reinspects_on_retry() {
    for retained_support in [false, true] {
        let fixture = PreparedTransferFixture::new().await;
        let original = fixture.command().await;
        let receiver = fixture.receiver();
        receiver.loses_reply.store(true, Ordering::SeqCst);
        assert!(fixture.execute(receiver.clone()).await.is_err());
        assert_eq!(receiver.requests.lock().unwrap().len(), 1);
        let settled = receiver.settled.lock().unwrap().clone().unwrap();
        assert_pending(&fixture, &original).await;

        receiver
            .refuses_transfer
            .store(!retained_support, Ordering::SeqCst);
        let retry = fixture.execute(receiver.clone()).await;
        assert_eq!(receiver.inspections.load(Ordering::SeqCst), 2);
        {
            let calls = receiver.requests.lock().unwrap();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[0], calls[1]);
        }
        if retained_support {
            let proof = retry.unwrap();
            assert_eq!(proof.resources, settled);
            assert_eq!(
                fixture.publish(proof).await.unwrap(),
                Confirmed::Applied(())
            );
            assert_published(&fixture, &original).await;
        } else {
            assert!(retry.is_err());
            assert_eq!(receiver.settled.lock().unwrap().as_ref(), Some(&settled));
            assert_pending(&fixture, &original).await;
        }
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_batch_refuses_missing_fresh_inspection_without_any_resource_effect() {
    let fixture = PreparedTransferFixture::new().await;
    let original = fixture.command().await;
    let receiver = fixture.receiver();
    receiver.refuses_inspection.store(true, Ordering::SeqCst);
    assert!(fixture.execute(receiver.clone()).await.is_err());
    assert_eq!(receiver.inspections.load(Ordering::SeqCst), 1);
    assert!(receiver.requests.lock().unwrap().is_empty());
    assert!(receiver.settled.lock().unwrap().is_none());
    assert_pending(&fixture, &original).await;
    fixture.database.drop().await.unwrap();
}
