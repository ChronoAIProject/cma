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
