use super::*;

impl FencedNativeFixture {
    // The caller's requested instant is on the host. Mongo alone decides when
    // the persisted retry is eligible for the numbered operation.
    pub(super) async fn wait_for_step(&self, id: &SandboxId, now: SystemTime) {
        if let Ok(wait) = now.duration_since(SystemTime::now()) {
            tokio::time::sleep(wait).await;
        }
        loop {
            let wait = self.remaining_retry_delay(id).await;
            if wait.is_zero() {
                return;
            }
            tokio::time::sleep(wait).await;
        }
    }

    pub(super) async fn remaining_retry_delay(&self, id: &SandboxId) -> Duration {
        let row = self
            .database
            .collection::<Document>("sandboxes")
            .find_one(doc! { "_id": id.as_str() })
            .projection(doc! { "op_retry_at_ms": 1, "server_now": "$$NOW" })
            .await
            .unwrap()
            .unwrap();
        let now = row.get_datetime("server_now").unwrap().to_system_time();
        fixture_retry_due(&row)
            .and_then(|due| due.duration_since(now).ok())
            .unwrap_or_default()
    }

    pub(in crate::sandbox::worker_tests) async fn step_with_worker(
        &self,
        id: &SandboxId,
        now: SystemTime,
        worker: &SandboxWorker,
    ) {
        let inline = super::production_workers::ProductionWorkers::armed().is_none();
        assert!(inline, "an inline step while the 2 MiB witness is armed");
        self.wait_for_step(id, now).await;
        let progressed = worker.run_one(id, SystemTime::now()).await.unwrap();
        let stored = self.stored(id).await;
        assert!(
            progressed || !self.remaining_retry_delay(id).await.is_zero(),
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
