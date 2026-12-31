use cma_sandbox_adapter::acp_ownership::{
    captured_acp_owner_allows_write, captured_owner_revoked, complete_captured_owner_write,
};
use std::{
    cell::Cell,
    future::{pending, ready, Ready},
    time::Duration,
};

#[test]
fn only_an_expired_captured_owner_refuses() {
    assert!(captured_acp_owner_allows_write(None));
    assert!(captured_acp_owner_allows_write(Some(true)));
    assert!(!captured_acp_owner_allows_write(Some(false)));
}

#[tokio::test(start_paused = true)]
async fn no_owner_leaves_revocation_pending() {
    let result = tokio::time::timeout(
        Duration::from_millis(10),
        captured_owner_revoked(None::<Ready<()>>),
    )
    .await;
    assert!(result.is_err());
    let legacy = complete_captured_owner_write(
        None::<Ready<()>>,
        async {
            tokio::time::sleep(Duration::from_secs(6)).await;
            Ok(7)
        },
        || "expired",
        || "timeout",
    )
    .await;
    assert_eq!(legacy, Ok(7));
}

#[tokio::test(start_paused = true)]
async fn revocation_wins_before_a_simultaneously_ready_write() {
    let writes = Cell::new(0);
    let result = complete_captured_owner_write(
        Some(ready(())),
        async {
            writes.set(writes.get() + 1);
            Ok(())
        },
        || "expired",
        || "timeout",
    )
    .await;
    assert_eq!(result, Err("expired"));
    assert_eq!(writes.get(), 0);

    let now = tokio::time::Instant::now();
    let result = complete_captured_owner_write(
        Some(pending()),
        pending::<Result<(), &str>>(),
        || "expired",
        || "timeout",
    )
    .await;
    assert_eq!(result, Err("timeout"));
    assert_eq!(now.elapsed(), Duration::from_secs(5));
}
