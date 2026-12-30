use super::*;

#[tokio::test]
async fn a_matching_receipt_with_a_different_checkpoint_cannot_confirm_an_unknown_commit() {
    let memory = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&memory).await;
    let worker = worker(
        Arc::new(Faulty(memory.clone(), Fault::CompetingCheckpoint)),
        Scripted::new(every_step(&deletion.id)),
    );
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Lost(deletion.id.clone())
    );
    let record = memory.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(record.step, ErasureStep::RetireSandboxes);
    assert!(memory.committed(&record, None).await.unwrap());
    assert!(!memory
        .committed(
            &record,
            Some(&ErasureCheckpoint("inventory-progress".into()))
        )
        .await
        .unwrap());
}
