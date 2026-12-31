//! Respect the opening owner for ACP writes and reader revocation.
use std::{future::Future, time::Duration};

pub use super::acp_ownership_policy::{
    captured_acp_owner_allows_write, captured_revocation_plan, CapturedRevocation,
};

// formal: blocked — Wait for the original owner loss notification. | captured revocation future and std::future::pending | Use the checked captured_revocation_plan and await the original notification. | acp_ownership::no_owner_leaves_revocation_pending
pub async fn captured_owner_revoked(revoked: Option<impl Future<Output = ()>>) {
    match captured_revocation_plan(revoked) {
        CapturedRevocation::Captured(revoked) => revoked.await,
        CapturedRevocation::Legacy => std::future::pending().await,
    }
}

// formal: blocked — Scope the write to captured authority and its original budget. | Tokio biased select and timeout | Use captured_revocation_plan and prefer observed revocation when both futures are ready. | acp_ownership::revocation_wins_before_a_simultaneously_ready_write
pub async fn complete_captured_owner_write<T, E>(
    revoked: Option<impl Future<Output = ()>>,
    write: impl Future<Output = Result<T, E>>,
    expired: impl FnOnce() -> E,
    timed_out: impl FnOnce() -> E,
) -> Result<T, E> {
    let CapturedRevocation::Captured(revoked) = captured_revocation_plan(revoked) else {
        return write.await;
    };
    tokio::select! { biased;
        _ = revoked => Err(expired()),
        result = tokio::time::timeout(Duration::from_secs(5), write) => {
            result.map_err(|_| timed_out())?
        },
    }
}
