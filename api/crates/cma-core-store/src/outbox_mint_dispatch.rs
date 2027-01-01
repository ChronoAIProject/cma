//! Reserve the one dispatch of a credential request on its Sandbox.

use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{
    guarded::{transition_with_fence_where, GuardedWriteError, TransitionOutcome},
    outbox_debt_transaction::remaining_lease_filter,
};

/// Name the guard on the provisioning Sandbox while its lease still has the
/// given time left by the server's clock.
// formal: core — Forward the remaining lease time and the guard's key to the guarded transition on the caller's session. | driver boundary | The guarded write compares status and fence and reads the fence back after a miss. | guarded::rules::lifecycle_schema
pub async fn reserve_mint_dispatch(
    sandboxes: &Collection<Document>,
    sandbox_id: &str,
    write_fence: u64,
    remaining_ms: i64,
    guard_key: &str,
    session: &mut ClientSession,
) -> Result<TransitionOutcome, GuardedWriteError> {
    transition_with_fence_where(
        sandboxes,
        session,
        sandbox_id,
        write_fence,
        "provisioning",
        remaining_lease_filter(remaining_ms),
        doc! {"$set": {"mint_dispatch_guard_key": guard_key}},
    )
    .await
}
