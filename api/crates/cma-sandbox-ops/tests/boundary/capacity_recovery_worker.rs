use std::{future, time::Duration};

use cma_sandbox_ops::{
    capacity_attachment::attempt_capacity_attachment,
    capacity_attachment_routing::RecoveryAttachmentAction,
};
use layer2_core::sandbox::agent_capacity_recovery::{
    ports::RecoveryError, CapacityRecoveryDisposition,
};

#[tokio::test(start_paused = true)]
async fn only_timeout_and_unavailable_retry_the_same_claim() {
    use RecoveryAttachmentAction as Action;
    use RecoveryError as Error;

    assert_eq!(
        attempt_capacity_attachment(async { Ok(("original attachment", 71)) }).await,
        Action::Attached(("original attachment", 71)),
    );
    assert_eq!(
        attempt_capacity_attachment(async { Err::<(), _>(Error::Unavailable) }).await,
        Action::Retry,
    );
    for refusal in [
        Error::Disabled,
        Error::Unauthorized,
        Error::Conflict,
        Error::WorkspaceCapacityFull { limit: 7, live: 11 },
        Error::InvalidEvidence,
        Error::Disposition(CapacityRecoveryDisposition::ParentNotReady),
    ] {
        assert_eq!(
            attempt_capacity_attachment(async { Err::<(), _>(refusal.clone()) }).await,
            Action::Refuse(refusal),
        );
    }

    let task = tokio::spawn(attempt_capacity_attachment(future::pending::<
        Result<(), Error>,
    >()));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(14)).await;
    assert!(!task.is_finished());
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(task.await.unwrap(), Action::Retry);
}
