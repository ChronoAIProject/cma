use super::*;

#[tokio::test]
async fn collection_lost_replies_hold_until_acknowledged_and_reconstruct_exactly_once() {
    for stop in [
        CollectionBoundary::Selected,
        CollectionBoundary::SourceCommitted,
        CollectionBoundary::Acknowledged,
        CollectionBoundary::Closed,
    ] {
        let fixture = Fixture::new();
        let intent = fixture.intent("selected", true).await;
        let archive = fixture.collection(true).await;
        let reference = intent.retain(&archive).await;
        intent.prepare(&archive).await;
        assert!(complete_checked(
            archive,
            fixture.source(false).await,
            intent.binding.clone(),
            reference.clone(),
            intent.proof.clone(),
            (),
            move |at| {
                if std::mem::discriminant(&at) == std::mem::discriminant(&stop) {
                    Err(storage_error())
                } else {
                    Ok(())
                }
            }
        )
        .await
        .is_err());
        let source = fixture.source(false).await;
        let before = source.snapshot().await.unwrap();
        source.close().await.unwrap();
        let archive = fixture.collection(false).await;
        assert_eq!(
            archive.require_ready().await.is_err(),
            matches!(
                stop,
                CollectionBoundary::Selected | CollectionBoundary::SourceCommitted
            )
        );
        archive.close().await.unwrap();
        let receipt = fixture.finish(&intent, reference.clone()).await;
        assert_eq!(fixture.finish(&intent, reference).await, receipt);
        let source = fixture.source(false).await;
        let after = source.snapshot().await.unwrap();
        assert_eq!(
            after.revision,
            before.revision + i64::from(matches!(stop, CollectionBoundary::Selected))
        );
        assert_eq!((after.operations, after.authority), (0, 0));
        source.close().await.unwrap();
    }
}

#[tokio::test]
async fn collection_corrupt_pending_slot_or_artifact_holds_without_changing_source() {
    for sql in [
        "DELETE FROM collection_pending",
        "UPDATE collection_evidence SET pending=0",
        "UPDATE collection_artifacts SET payload=x'7b7d' WHERE kind=1",
        "DELETE FROM collection_artifacts WHERE kind=1",
        "UPDATE collection_artifacts SET ordinal=1 WHERE kind=1",
        "UPDATE collection_evidence SET request_bytes=request_bytes+1",
        "UPDATE collection_evidence SET artifacts_sha256=printf('%064d',0)",
        "UPDATE indexed_contexts SET sha256=printf('%064d',0)",
    ] {
        let fixture = Fixture::new();
        let intent = fixture.intent("selected", true).await;
        let archive = fixture.collection(true).await;
        let reference = intent.retain(&archive).await;
        intent.prepare(&archive).await;
        archive
            .storage
            .call(move |db| {
                db.execute_batch(sql).unwrap();
                Ok(())
            })
            .await
            .unwrap();
        assert!(archive.require_ready().await.is_err());
        assert!(archive
            .pending_collection(intent.binding.clone())
            .await
            .is_err());
        assert!(complete_collection_held(
            archive,
            fixture.source(false).await,
            intent.binding,
            reference,
            intent.proof,
            ()
        )
        .await
        .is_err());
        let source = fixture.source(false).await;
        assert_eq!(source.snapshot().await.unwrap().operations, 1);
        source.close().await.unwrap();
    }
}

#[tokio::test]
async fn collection_ack_storage_failure_preserves_evidence_and_holds_without_source_replay() {
    let fixture = Fixture::new();
    let intent = fixture.intent("selected", true).await;
    let archive = fixture.collection(true).await;
    let reference = intent.retain(&archive).await;
    intent.prepare(&archive).await;
    // Fault at the acknowledgement write, after the independent source commit.
    archive.storage.call(|db| {
        db.execute_batch("CREATE TEMP TRIGGER fail_ack BEFORE INSERT ON collection_acknowledgements BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
        Ok(())
    }).await.unwrap();
    let error = complete_collection_held(
        archive,
        fixture.source(false).await,
        intent.binding.clone(),
        reference.clone(),
        intent.proof.clone(),
        (),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "mutation_ledger_storage_hold");
    let source = fixture.source(false).await;
    let before = source.snapshot().await.unwrap();
    assert_eq!((before.operations, before.authority), (0, 0));
    source.close().await.unwrap();
    let archive = fixture.collection(false).await;
    assert_eq!(
        crate::ledger_storage::reserve::remaining(&fixture.path).unwrap(),
        0
    );
    assert!(archive.require_ready().await.is_err());
    assert_eq!(
        archive
            .pending_collection(intent.binding.clone())
            .await
            .unwrap(),
        Some(reference.clone())
    );
    assert_eq!(
        archive
            .read_collection(intent.binding.clone(), reference.clone())
            .await
            .unwrap()
            .originals(),
        intent.bytes.each_ref().map(Vec::as_slice)
    );
    assert!(archive
        .collection_completion(intent.binding.clone(), reference.clone())
        .await
        .unwrap()
        .is_none());
    archive.close().await.unwrap();
    // A storage error spends the archive reserve. Reopening must not refill it
    // or turn a retry into successful completion without qualified repair.
    let error = complete_collection_held(
        fixture.collection(false).await,
        fixture.source(false).await,
        intent.binding.clone(),
        reference,
        intent.proof.clone(),
        (),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "mutation_ledger_storage_hold");
    assert_eq!(
        crate::ledger_storage::reserve::remaining(&fixture.path).unwrap(),
        0
    );
    let source = fixture.source(false).await;
    assert_eq!(source.snapshot().await.unwrap(), before);
    source.close().await.unwrap();
}

#[tokio::test]
async fn collection_cold_acknowledgement_refuses_missing_corrupt_or_conflicting_state() {
    for sql in [
        "DELETE FROM collection_acknowledgements",
        "UPDATE collection_acknowledgements SET receipt=x'7b7d'",
        "UPDATE collection_acknowledgements SET receipt_sha256=printf('%064d',0)",
        "UPDATE collection_artifacts SET payload=x'7b7d' WHERE kind=2",
        "UPDATE retired_groups SET complete=0",
        "DELETE FROM retired_operations",
    ] {
        let fixture = Fixture::new();
        let intent = fixture.intent("selected", true).await;
        let archive = fixture.collection(true).await;
        let reference = intent.retain(&archive).await;
        intent.prepare(&archive).await;
        archive.close().await.unwrap();
        fixture.finish(&intent, reference.clone()).await;
        let source = fixture.source(false).await;
        let before = source.snapshot().await.unwrap();
        source.close().await.unwrap();
        let archive = fixture.collection(false).await;
        archive
            .storage
            .call(move |db| {
                db.execute_batch(sql).unwrap();
                Ok(())
            })
            .await
            .unwrap();
        assert!(complete_collection_held(
            archive,
            fixture.source(false).await,
            intent.binding,
            reference,
            intent.proof,
            ()
        )
        .await
        .is_err());
        let source = fixture.source(false).await;
        assert_eq!(source.snapshot().await.unwrap(), before);
        source.close().await.unwrap();
    }
}

#[tokio::test]
async fn collection_cold_acknowledgement_refuses_receipt_for_another_source_context() {
    use crate::mutation_ledger::retirement_inventory::DeactivationReceipt;

    let fixture = Fixture::new();
    let intent = fixture.intent("selected", true).await;
    let archive = fixture.collection(true).await;
    let reference = intent.retain(&archive).await;
    intent.prepare(&archive).await;
    archive.close().await.unwrap();
    let original = fixture.finish(&intent, reference.clone()).await;

    // An internally valid receipt can still name a different source context.
    let other = CollectionCompletion::new(
        &reference,
        &intent.evidence(),
        &intent.proof,
        DeactivationReceipt {
            source_sha256: original.source_sha256,
            before_sha256: "0".repeat(64),
            after_sha256: original.after_sha256,
            operations: original.operations,
            authority: original.authority,
            cleanup: original.cleanup,
            before_revision: original.before_revision,
            after_revision: original.after_revision,
            free_pages_before: original.free_pages_before,
            free_pages_after: original.free_pages_after,
        },
    )
    .unwrap();
    let archive = fixture.collection(false).await;
    archive
        .storage
        .call(move |db| {
            db.execute(
                "UPDATE collection_acknowledgements SET receipt_sha256=?,receipt=?",
                rusqlite::params![other.receipt_sha256, serde_json::to_vec(&other).unwrap()],
            )
            .unwrap();
            Ok(())
        })
        .await
        .unwrap();
    archive.close().await.unwrap();

    let archive = fixture.collection(false).await;
    assert!(
        archive
            .verify_indexed(intent.proof.clone())
            .await
            .unwrap()
            .complete
    );
    assert!(archive
        .collection_completion(intent.binding, reference)
        .await
        .is_err());
    archive.close().await.unwrap();
}

#[tokio::test]
async fn collection_successor_can_read_original_acknowledgement_with_original_binding() {
    let fixture = Fixture::new();
    let intent = fixture.intent("selected", true).await;
    let archive = fixture.collection(true).await;
    let reference = intent.retain(&archive).await;
    intent.prepare(&archive).await;
    archive.close().await.unwrap();

    // The same runtime configuration is insufficient to resume a pending
    // deactivation against a different SQLite store.
    let foreign = Ledger::open_historical_fixture(
        fixture.root.join("unrelated"),
        fixture.config.clone(),
        true,
        32_768,
    )
    .await
    .unwrap();
    assert!(complete_collection_held(
        fixture.collection(false).await,
        foreign,
        intent.binding.clone(),
        reference.clone(),
        intent.proof.clone(),
        (),
    )
    .await
    .is_err());
    let archive = fixture.collection(false).await;
    assert_eq!(
        archive
            .pending_collection(intent.binding.clone())
            .await
            .unwrap(),
        Some(reference.clone())
    );
    assert!(archive.require_ready().await.is_err());
    archive.close().await.unwrap();
    let original = fixture.finish(&intent, reference.clone()).await;

    let mut config = fixture.config.clone();
    config.generation += 1;
    let archive = Archive::open_version(
        fixture.path.clone(),
        config.clone(),
        fixture.id.clone(),
        false,
        32_768,
        Version::Collection,
    )
    .await
    .unwrap();
    let mut successor = intent.binding.clone();
    successor.generation = config.generation;
    assert!(archive
        .collection_completion(successor, reference.clone())
        .await
        .is_err());
    assert_eq!(
        archive
            .collection_completion(intent.binding, reference)
            .await
            .unwrap(),
        Some(original)
    );
    assert_eq!(
        archive
            .authorize(&[fixture.records("selected").0])
            .await
            .unwrap_err()
            .code,
        "mutation_resource_retired"
    );
    archive
        .authorize(&[fixture.records("unrelated").0])
        .await
        .unwrap();
    archive.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn collection_cancellation_owns_exclusion_through_acknowledgement_and_both_closes() {
    for stop in [
        CollectionBoundary::Selected,
        CollectionBoundary::SourceCommitted,
        CollectionBoundary::Acknowledged,
        CollectionBoundary::Closed,
    ] {
        let fixture = Fixture::new();
        let intent = fixture.intent("selected", true).await;
        let archive = fixture.collection(true).await;
        let reference = intent.retain(&archive).await;
        intent.prepare(&archive).await;
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        let owned = gate.clone().lock_owned().await;
        let entered = Arc::new(tokio::sync::Notify::new());
        let signal = entered.clone();
        let (release, wait) = std::sync::mpsc::channel();
        let task = tokio::spawn(complete_checked(
            archive,
            fixture.source(false).await,
            intent.binding.clone(),
            reference.clone(),
            intent.proof.clone(),
            owned,
            move |at| {
                if std::mem::discriminant(&at) == std::mem::discriminant(&stop) {
                    signal.notify_one();
                    wait.recv_timeout(std::time::Duration::from_secs(10))
                        .map_err(|_| invalid())?;
                }
                Ok(())
            },
        ));
        tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
            .await
            .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(gate.try_lock().is_err());
        release.send(()).unwrap();
        let _finished = tokio::time::timeout(std::time::Duration::from_secs(10), gate.lock())
            .await
            .unwrap();
        let archive = fixture.collection(false).await;
        archive.require_ready().await.unwrap();
        let receipt = archive
            .collection_completion(intent.binding.clone(), reference.clone())
            .await
            .unwrap()
            .unwrap();
        archive.close().await.unwrap();
        assert_eq!(fixture.finish(&intent, reference).await, receipt);
    }
}
