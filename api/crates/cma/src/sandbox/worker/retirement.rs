//! Whole-Sandbox retirement runs on the durable outbox after a local seal.

use std::time::Duration;

use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;

/// Discovery supplies the current MongoDB Retire lease. The publication
/// transaction rechecks its fence, original seal and settlement evidence.
pub(crate) async fn resume_retirement(
    store: &MongoSandboxStore,
    target: &RetireTarget<'_>,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, SandboxStoreError> {
    store.publish_retirement(target, now_ms, retention).await
}
