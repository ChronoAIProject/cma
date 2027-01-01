use std::{cell::RefCell, future::ready};

use cma_sandbox_domain::status::AgentStatus::{self, *};
use cma_sandbox_ops::{
    agent_worker::ownership_pacing::{defer_ownership_retry, finish_ownership_attempt},
    lifecycle_failure::{LifecycleAttempt, Phase},
};
use layer2_core::sandbox::store::SandboxStoreError;

const STATUSES: [AgentStatus; 11] = [
    Starting,
    Ready,
    Working,
    WaitingApproval,
    Paused,
    Stopping,
    Stopped,
    Restarting,
    Deleting,
    Failed,
    Deleted,
];

#[tokio::test]
async fn handoff_preserves_work_and_background_finality() {
    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    for status in std::iter::once(None).chain(STATUSES.map(Some)) {
        let calls = RefCell::new(Vec::new());
        let agent = status.map(|status| {
            let mut agent = super::skill_cases::fixture_agent();
            agent.status = status;
            agent
        });
        finish_ownership_attempt(
            async {
                calls.borrow_mut().push("read");
                Ok(agent)
            },
            || calls.borrow_mut().push("detach"),
            || async {
                calls.borrow_mut().push("foreground");
                Ok(())
            },
            || async {
                calls.borrow_mut().push("background");
                Ok(())
            },
            &attempt,
        )
        .await
        .unwrap();
        let expected: &[&str] = match status {
            None | Some(Stopped | Deleted) => &["read", "detach", "foreground"],
            Some(Failed) => &["read", "detach", "background"],
            _ => &["read"],
        };
        assert_eq!(calls.into_inner(), expected, "{status:?}");
    }
    let failure = finish_ownership_attempt(
        ready(Err(SandboxStoreError::Conflict)),
        || panic!("failed Store read cannot detach custody"),
        || async { panic!("failed Store read cannot hand off") },
        || async { panic!("failed Store read cannot hand off in the background") },
        &attempt,
    )
    .await
    .unwrap_err();
    assert_eq!(
        failure.observation.origin,
        cma_sandbox_ops::lifecycle_failure::Origin::PostWorkRead,
    );
}

#[tokio::test(start_paused = true)]
async fn defer_only_background_work_without_control_intent() {
    use layer2_core::sandbox::AgentStopReason;

    for status in STATUSES {
        let mut agent = super::skill_cases::fixture_agent();
        agent.status = status;
        let accepted = matches!(status, Starting | Ready | Working | WaitingApproval);
        assert_eq!(
            defer_ownership_retry(ready(true), || ready(Ok(Some(agent.clone())))).await,
            accepted
        );
        agent.requested_stop_reason = Some(AgentStopReason::Owner);
        assert!(!defer_ownership_retry(ready(true), || ready(Ok(Some(agent.clone())))).await);
        agent.requested_stop_reason = None;
        agent.deleted_at = Some("2026-09-05T00:00:00Z".into());
        assert!(!defer_ownership_retry(ready(true), || ready(Ok(Some(agent)))).await);
    }
    assert!(!defer_ownership_retry(ready(true), || ready(Ok(None))).await);
    assert!(!defer_ownership_retry(ready(true), || ready(Err(SandboxStoreError::Conflict))).await);
    assert!(!defer_ownership_retry(ready(true), std::future::pending).await);
    assert!(
        !defer_ownership_retry(ready(false), || async {
            panic!("no Agent read without deferral")
        })
        .await
    );
}
