use super::*;

fn local() -> (
    cmaeg_core::channel::ChannelDefinition,
    SenderStopCoordinator,
    Arc<super::super::sender_stop_store::Recording>,
) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let definition = serde_json::from_str(include_str!(
        "../../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    let keys = Arc::new(
        cmaeg_core::seal::MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([31; 32])))
            .unwrap(),
    );
    let records =
        crate::records::RecordClient::new("https://records.example", "fixture-service").unwrap();
    let mut coordinator = SenderStopCoordinator::new(records, keys, "https://issuer.example");
    let recording = coordinator.recording();
    (definition, coordinator, recording)
}

#[tokio::test(start_paused = true)]
async fn drain_timeout_and_cancel_without_sockets_keep_closing_until_original_retry() {
    let (definition, mut coordinator, recording) = local();
    coordinator.timeout(Duration::from_secs(1));
    let mut permit = coordinator
        .begin_dispatch(&definition, 1, digest(&"archive"))
        .unwrap();
    permit.start().unwrap();
    assert!(matches!(
        coordinator
            .close_channel(&definition, 1, digest(&"delete"))
            .await,
        Err(StopError::Uncertain)
    ));
    assert_eq!(stages(&recording), [Requested]);
    assert!(coordinator
        .begin_dispatch(&definition, 1, digest(&"late"))
        .is_err());
    permit.finish_dispatch(&Ok::<_, RestError>(()));
    coordinator
        .close_channel(&definition, 1, digest(&"delete"))
        .await
        .unwrap();
    assert_eq!(
        stages(&recording),
        [Requested, BarrierRecorded, ReceiptRecorded]
    );

    let (definition, coordinator, recording) = local();
    let permit = coordinator
        .begin_dispatch(&definition, 1, digest(&"read"))
        .unwrap();
    {
        let close = coordinator.close_channel(&definition, 1, digest(&"rotate"));
        tokio::pin!(close);
        assert!(futures_util::poll!(&mut close).is_pending());
    }
    drop(permit);
    assert_eq!(stages(&recording), [Requested]);
    assert!(coordinator.is_closing(&definition));
    coordinator
        .close_channel(&definition, 1, digest(&"rotate"))
        .await
        .unwrap();
    assert_eq!(
        stages(&recording),
        [Requested, BarrierRecorded, ReceiptRecorded]
    );
}

#[tokio::test]
async fn publication_and_storage_failure_without_sockets_preserve_version_floor() {
    for failure in [Requested, BarrierRecorded, ReceiptRecorded] {
        let (definition, coordinator, recording) = local();
        *recording.fail.lock().unwrap() = Some(failure);
        assert!(coordinator
            .close_channel(&definition, 1, digest(&"rotate"))
            .await
            .is_err());
        assert!(!stages(&recording).contains(&failure));
        assert!(coordinator
            .begin_dispatch(&definition, 2, digest(&"late"))
            .is_err());
        *recording.fail.lock().unwrap() = None;
        let closed = coordinator
            .close_channel(&definition, 1, digest(&"rotate"))
            .await
            .unwrap();
        // Receipt recovery must match the original operation.
        drop(closed);
        coordinator
            .recover_publication(&definition, 2, digest(&"wrong"))
            .await;
        assert!(coordinator
            .begin_dispatch(&definition, 2, digest(&"late"))
            .is_err());
        coordinator
            .recover_publication(&definition, 2, digest(&"rotate"))
            .await;
        assert!(coordinator
            .begin_dispatch(&definition, 1, digest(&"stale"))
            .is_err());
        let old_high_water = recording
            .receipt
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .stop_sequence
            .get();
        let mut permit = coordinator
            .begin_dispatch(&definition, 2, digest(&"fresh"))
            .unwrap();
        permit.start().unwrap();
        permit.finish_dispatch(&Ok::<_, RestError>(()));
        coordinator
            .close_channel(&definition, 2, digest(&"delete"))
            .await
            .unwrap();
        assert!(
            recording
                .receipt
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .effects
                .high_water
                > old_high_water
        );
    }
}

#[tokio::test]
async fn closing_without_sockets_rejects_new_and_not_yet_sent_permits() {
    let (definition, coordinator, recording) = local();
    let mut admitted = coordinator
        .begin_dispatch(&definition, 1, digest(&"archive"))
        .unwrap();
    let close = coordinator.close_channel(&definition, 1, digest(&"rotate"));
    tokio::pin!(close);
    assert!(futures_util::poll!(&mut close).is_pending());
    assert!(coordinator
        .begin_dispatch(&definition, 1, digest(&"late"))
        .is_err());
    assert!(admitted.start().is_err());
    assert_eq!(stages(&recording), [Requested]);
    drop(admitted);
    close.await.unwrap();
    assert_eq!(
        stages(&recording),
        [Requested, BarrierRecorded, ReceiptRecorded]
    );
}

#[tokio::test]
async fn concurrent_drain_without_sockets_waits_for_every_registered_sender() {
    let (definition, coordinator, recording) = local();
    let gates = [Gate::new(), Gate::new()];
    let mut tasks = Vec::new();
    for gate in &gates {
        let mut permit = coordinator
            .begin_dispatch(&definition, 1, digest(&"archive"))
            .unwrap();
        let gate = gate.clone();
        tasks.push(tokio::spawn(async move {
            permit.start().unwrap();
            gate.pause().await;
            permit.finish_dispatch(&Ok::<_, RestError>(()));
        }));
    }
    for gate in &gates {
        gate.entered().await;
    }
    let close = coordinator.close_channel(&definition, 1, digest(&"delete"));
    tokio::pin!(close);
    assert!(futures_util::poll!(&mut close).is_pending());
    gates[1].release().await;
    tasks.pop().unwrap().await.unwrap();
    assert!(futures_util::poll!(&mut close).is_pending());
    assert_eq!(stages(&recording), [Requested]);
    gates[0].release().await;
    tasks.pop().unwrap().await.unwrap();
    close.await.unwrap();
    assert_eq!(
        stages(&recording),
        [Requested, BarrierRecorded, ReceiptRecorded]
    );
}

#[tokio::test]
async fn cancellation_and_unknown_outcomes_without_sockets_never_record_stop_evidence() {
    for cancel in [true, false] {
        let (definition, coordinator, recording) = local();
        let mut permit = coordinator
            .begin_dispatch(&definition, 1, digest(&"archive"))
            .unwrap();
        let gate = Gate::new();
        let task_gate = gate.clone();
        let task = tokio::spawn(async move {
            permit.start().unwrap();
            task_gate.pause().await;
            permit.finish_dispatch(&Err::<(), _>(RestError::Unknown));
        });
        gate.entered().await;
        let close = coordinator.close_channel(&definition, 1, digest(&"delete"));
        tokio::pin!(close);
        assert!(futures_util::poll!(&mut close).is_pending());
        if cancel {
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
        } else {
            gate.release().await;
            task.await.unwrap();
        }
        assert!(matches!(close.await, Err(StopError::Uncertain)));
        assert_eq!(stages(&recording), [Requested]);
        assert!(recording.receipt.lock().unwrap().is_none());
    }
}

#[tokio::test]
async fn bounded_journal_without_sockets_reuses_completed_capacity() {
    let (definition, coordinator, recording) = local();
    let mut permits = Vec::new();
    for _ in 0..256 {
        permits.push(
            coordinator
                .begin_dispatch(&definition, 1, digest(&"read"))
                .unwrap(),
        );
    }
    assert!(matches!(
        coordinator.begin_dispatch(&definition, 1, digest(&"overflow")),
        Err(StopError::Capacity)
    ));
    drop(permits);
    for _ in 0..1024 {
        drop(
            coordinator
                .begin_dispatch(&definition, 1, digest(&"read"))
                .unwrap(),
        );
    }
    coordinator
        .close_channel(&definition, 1, digest(&"delete"))
        .await
        .unwrap();
    let receipt = recording.receipt.lock().unwrap().clone().unwrap();
    assert_eq!(receipt.effects.high_water, 1281);
    assert_eq!(receipt.effects.unresolved_count, 0);
}

#[tokio::test]
async fn publication_without_sockets_requires_version_above_closed_watermark() {
    let (definition, coordinator, _) = local();
    let closed = coordinator
        .close_channel(&definition, 7, digest(&"rotate"))
        .await
        .unwrap();
    closed.published(7).await;
    assert!(coordinator.is_closing(&definition));
    coordinator
        .recover_publication(&definition, 6, digest(&"rotate"))
        .await;
    assert!(coordinator.is_closing(&definition));
    coordinator
        .recover_publication(&definition, 8, digest(&"rotate"))
        .await;
    assert!(coordinator
        .begin_dispatch(&definition, 7, digest(&"stale"))
        .is_err());
    assert!(coordinator
        .begin_dispatch(&definition, 8, digest(&"fresh"))
        .is_ok());
}

#[tokio::test]
async fn observed_publication_without_sockets_recovers_without_receipts_and_advances_fence() {
    let (definition, coordinator, _) = local();
    let closed = coordinator
        .close_channel(&definition, 1, digest(&"rotate"))
        .await
        .unwrap();
    drop(closed);
    coordinator.observe_publication(&definition, 1);
    assert!(coordinator.is_closing(&definition));
    coordinator.observe_publication(&definition, 9);
    assert!(!coordinator.is_closing(&definition));
    for stale in [1, 2, 8] {
        assert!(coordinator
            .begin_dispatch(&definition, stale, digest(&"stale"))
            .is_err());
    }
    drop(
        coordinator
            .begin_dispatch(&definition, 9, digest(&"fresh"))
            .unwrap(),
    );
    coordinator
        .close_channel(&definition, 9, digest(&"rotate-again"))
        .await
        .unwrap();
    coordinator.observe_publication(&definition, 2);
    assert!(coordinator.is_closing(&definition));
    coordinator.observe_publication(&definition, 10);
    assert!(coordinator
        .begin_dispatch(&definition, 9, digest(&"stale"))
        .is_err());
    assert!(coordinator
        .begin_dispatch(&definition, 10, digest(&"fresh"))
        .is_ok());
}

#[tokio::test]
async fn observed_publication_without_sockets_never_reopens_delete_tombstone() {
    let (definition, coordinator, _) = local();
    coordinator
        .close_for_delete(&definition, 1, digest(&"delete"))
        .await
        .unwrap();
    coordinator.observe_publication(&definition, 9);
    coordinator
        .recover_publication(&definition, 9, digest(&"delete"))
        .await;
    assert!(coordinator.is_closing(&definition));
    assert!(coordinator
        .begin_dispatch(&definition, 9, digest(&"deleted"))
        .is_err());
}

#[tokio::test]
async fn observed_publication_without_sockets_never_reopens_incomplete_or_unresolved_stop() {
    let (definition, coordinator, recording) = local();
    *recording.fail.lock().unwrap() = Some(ReceiptRecorded);
    assert!(coordinator
        .close_channel(&definition, 1, digest(&"rotate"))
        .await
        .is_err());
    coordinator.observe_publication(&definition, 9);
    assert!(coordinator.is_closing(&definition));

    let (definition, coordinator, recording) = local();
    let mut permit = coordinator
        .begin_dispatch(&definition, 1, digest(&"archive"))
        .unwrap();
    permit.start().unwrap();
    let close = coordinator.close_channel(&definition, 1, digest(&"rotate"));
    tokio::pin!(close);
    assert!(futures_util::poll!(&mut close).is_pending());
    // Recovery must not wait for the drain lock while this caller holds a permit.
    coordinator.observe_publication(&definition, 9);
    assert!(coordinator.is_closing(&definition));
    permit.finish_dispatch(&Err::<(), _>(RestError::Unknown));
    assert!(matches!(close.await, Err(StopError::Uncertain)));
    coordinator.observe_publication(&definition, 9);
    assert!(coordinator.is_closing(&definition));
    assert_eq!(stages(&recording), [Requested]);
    assert!(coordinator
        .begin_dispatch(&definition, 9, digest(&"late"))
        .is_err());
}
