//! Whole-Sandbox retirement runs on the durable outbox after a local seal.

use std::time::Duration;

use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SubjectId;

use crate::sandbox::fenced_timeout::OperationContext;

/// A settlement wake prompts a review of durable debt. It grants no authority
/// to call the receiver or publish a terminal parent.
pub(crate) async fn resume_retirement(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    owner: &SubjectId,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, SandboxStoreError> {
    store
        .publish_retirement(
            &RetireTarget {
                sandbox_id: &ctx.sandbox_id,
                owner,
                op_id: &ctx.lease.op_id,
                write_fence: ctx.lease.op_fence,
            },
            now_ms,
            retention,
        )
        .await
}
