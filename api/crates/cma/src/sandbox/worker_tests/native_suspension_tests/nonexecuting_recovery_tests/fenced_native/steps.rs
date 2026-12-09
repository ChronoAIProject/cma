use super::*;

impl FencedNativeFixture {
    pub(in crate::sandbox::worker_tests) async fn step_with_worker(
        &self,
        id: &SandboxId,
        now: SystemTime,
        worker: &SandboxWorker,
    ) {
        let inline = super::production_workers::ProductionWorkers::armed().is_none();
        assert!(inline, "an inline step while the 2 MiB witness is armed");
        let due = self.retry_at(id).await.map_or(now, |retry| retry.max(now));
        if let Ok(wait) = due.duration_since(SystemTime::now()) {
            tokio::time::sleep(wait).await;
        }
        let progressed = worker.run_one(id, SystemTime::now()).await.unwrap();
        let stored = self.stored(id).await;
        assert!(
            progressed
                || self
                    .retry_at(id)
                    .await
                    .is_some_and(|retry| retry > SystemTime::now()),
            "numbered operation did not run: {stored:?}"
        );
    }
}

#[test]
fn retry_due_decodes_absence_null_and_writer_timestamp() {
    assert_eq!(fixture_retry_due(&doc! {}), None);
    assert_eq!(fixture_retry_due(&doc! {"op_retry_at_ms": null}), None);
    assert_eq!(
        fixture_retry_due(&doc! {"op_retry_at_ms": 123_i64}),
        Some(SystemTime::UNIX_EPOCH + Duration::from_millis(123))
    );
}

#[test]
#[should_panic(expected = "retry time must be a BSON Int64")]
fn retry_due_rejects_malformed_bson() {
    let _ = fixture_retry_due(&doc! {"op_retry_at_ms": "123"});
}
