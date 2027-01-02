use super::read_work_parent;
use layer2_core::sandbox::store::SandboxStoreError;
use std::future::{pending, ready};
use std::time::Duration;
use tokio::time::Instant;

#[tokio::test(start_paused = true)]
async fn parent_read_preserves_timeout_absence_and_store_failure() {
    let started = Instant::now();
    assert_eq!(
        read_work_parent(pending()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(started.elapsed(), Duration::from_secs(3));

    assert_eq!(
        read_work_parent(ready(Ok(None))).await,
        Err(SandboxStoreError::NotFound)
    );
    let error = SandboxStoreError::Unavailable("parent read failed".into());
    assert_eq!(
        read_work_parent(ready(Err(error.clone()))).await,
        Err(error)
    );
    assert_eq!(started.elapsed(), Duration::from_secs(3));
}
