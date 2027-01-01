//! Finish retained inspection park retirement without reopening its receiver.

use std::future::Future;

use layer2_core::{sandbox::store::SandboxStoreError, AgentId};

use super::retained_connection_rules::retained_park_still_blocks;

// formal: blocked — Return after the first Store refusal and consult the local retirement only for a parked attached receiver. | Store future, live registry and retirement mutex | retained_park_still_blocks | retained_connection::held_retirement_keeps_park_and_command_order
pub async fn parked_for_reconciliation(
    read_park: impl Future<Output = Result<bool, SandboxStoreError>>,
    attached: impl FnOnce() -> bool,
    pending: impl FnOnce() -> Result<bool, SandboxStoreError>,
) -> Result<bool, SandboxStoreError> {
    if !read_park.await? {
        return Ok(false);
    }
    let attached = attached();
    let pending = if attached { pending()? } else { false };
    Ok(retained_park_still_blocks(attached, pending))
}

// formal: blocked — Preserve the Store observation, release the original held attempt under its mutex and wake only after the release returns. | Store future, retirement mutex and command wake | First Store or release refusal | retained_connection::held_retirement_keeps_park_and_command_order
pub async fn finish_attached_retirement(
    agent: &AgentId,
    complete: impl Future<Output = Result<bool, SandboxStoreError>>,
    release: impl FnOnce() -> Result<(), SandboxStoreError>,
    wake: impl FnOnce(),
) -> Result<(), SandboxStoreError> {
    match complete.await {
        Ok(true) => {
            release()?;
            wake();
        }
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(agent_id = %agent, %error, "Completing a consumed Agent inspection park retirement failed");
        }
    }
    Ok(())
}
