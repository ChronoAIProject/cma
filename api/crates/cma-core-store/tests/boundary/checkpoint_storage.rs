use cma_core_store::checkpoint_storage::{CheckpointBlobStore, RetiredCheckpointStorage};
use layer3_adapter::{hosted::CheckpointArchiveDownload, AdapterError, Result};
use std::sync::Mutex;

/// A store whose delete succeeds, to observe the inherited finalisation.
#[derive(Default)]
struct Deleting(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl CheckpointBlobStore for Deleting {
    async fn download(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: u64,
    ) -> Result<CheckpointArchiveDownload> {
        unreachable!("finalisation reads no object")
    }

    async fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap().push(key.into());
        Ok(())
    }
}

#[tokio::test]
async fn a_retired_store_refuses_every_object_and_settles_no_delete() {
    let retired: &dyn CheckpointBlobStore = &RetiredCheckpointStorage;
    let refused = |error: AdapterError| matches!(error, AdapterError::Unsupported(message) if message.starts_with("CMA checkpoint storage is retired"));
    assert!(refused(
        retired
            .download("key", "historical.cma", &"a".repeat(64), 1)
            .await
            .err()
            .unwrap()
    ));
    assert!(refused(retired.delete("key").await.unwrap_err()));
    assert!(refused(retired.finalize_delete("key").await.unwrap_err()));

    let deleting = Deleting::default();
    assert!(!deleting.finalize_delete("key-a").await.unwrap());
    assert_eq!(*deleting.0.lock().unwrap(), ["key-a"]);
}
