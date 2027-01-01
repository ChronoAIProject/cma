use cma_sandbox_ops::agent_worker::restart_attempt_rules::{
    restart_dispatch_route, RestartDispatch,
};

#[test]
fn pinned_restart_requires_a_clock_before_cutoff() {
    assert!(matches!(
        restart_dispatch_route::<_, &str>(Some("original request"), Ok(10), 11),
        Ok(RestartDispatch::Proceed {
            request: "original request",
            sampled_at_ms: 10
        })
    ));
    assert!(matches!(
        restart_dispatch_route::<&str, &str>(None, Ok(10), 11),
        Ok(RestartDispatch::Superseded)
    ));
    for pin in [None, Some("original request")] {
        for now in [11, 12] {
            assert!(matches!(
                restart_dispatch_route::<_, &str>(pin, Ok(now), 11),
                Ok(RestartDispatch::Rollback)
            ));
        }
        assert!(matches!(
            restart_dispatch_route(pin, Err("clock unavailable"), 11),
            Err("clock unavailable")
        ));
    }
}

#[tokio::test]
async fn restart_observes_timer_custody_and_provider_in_order() {
    use cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss;
    use cma_sandbox_ops::agent_worker::restart_attempt::{select_restart_attempt, RestartAttempt};
    use layer3_adapter::AdapterError;
    use std::future::{pending, poll_fn, ready};

    let first = select_restart_attempt::<u64>(
        ready(()),
        poll_fn(|_| panic!("custody polled after the deadline")),
        poll_fn(|_| panic!("Restart provider polled after the deadline")),
    )
    .await;
    assert!(matches!(first, RestartAttempt::TimerElapsed));

    let second = select_restart_attempt::<u64>(
        pending(),
        ready(CustodyLoss::Withdrawn),
        poll_fn(|_| panic!("Restart provider polled after custody withdrawal")),
    )
    .await;
    assert!(matches!(
        second,
        RestartAttempt::CustodyLost(CustodyLoss::Withdrawn)
    ));

    let provider =
        select_restart_attempt(pending(), pending(), ready(Ok("original receipt"))).await;
    assert!(matches!(
        provider,
        RestartAttempt::Provider(Ok("original receipt"))
    ));

    let error = AdapterError::Rejected("original provider refusal".into());
    let provider =
        select_restart_attempt::<u64>(pending(), pending(), ready(Err(error.clone()))).await;
    assert!(matches!(provider, RestartAttempt::Provider(Err(observed)) if observed == error));
}
#[tokio::test]
async fn restart_runtime_uses_only_a_qualified_original_receiver() {
    use cma_sandbox_ops::agent_worker::{
        restart_runtime::runtime_is_pinned, support::AgentContext,
    };
    use layer2_core::sandbox::{
        store::AgentRuntimeLineage, SandboxStatus, WorkspaceStatus, Worktree, WorktreeStatus,
    };
    use layer3_adapter::{AdapterError, RuntimeHandle};
    use std::{cell::Cell, future::poll_fn};

    let (mut sandbox, status) = super::runtime_authority_fixture();
    sandbox.status = SandboxStatus::Active;
    let mut workspace = super::worker_custody::workspace_fixture(&sandbox);
    workspace.status = WorkspaceStatus::Ready;
    let agent = super::retained_agent_fixture::agent_fixture();
    let pin = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: status.generation,
        home_identity: status.home_identity.clone(),
        boot_id: status.boot_id.clone(),
    };
    let mut context = AgentContext {
        worktree: Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: sandbox.id.clone(),
            owner: agent.owner.clone(),
            name: "tree".into(),
            path: "path".into(),
            branch: "branch".into(),
            base_commit: "base".into(),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id),
            revision: 1,
        },
        sandbox,
        workspace,
        runtime: RuntimeHandle::new("original-runtime"),
        runtime_status: None,
    };
    context.workspace.status = WorkspaceStatus::Preparing;
    assert!(
        !runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read before the Workspace is ready")),
        )
        .await
    );
    context.workspace.status = WorkspaceStatus::Ready;
    context.runtime_status = Some(status.clone());
    assert!(
        runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read with a cached original runtime")),
        )
        .await
    );
    context.runtime_status.as_mut().unwrap().boot_id = "b".repeat(32);
    assert!(
        !runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read after a different cached boot")),
        )
        .await
    );
    context.runtime_status.as_mut().unwrap().boot_id = "not-a-boot".into();
    assert!(
        !runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read after an invalid cached status")),
        )
        .await
    );

    context.runtime_status = None;
    let reads = Cell::new(0);
    assert!(
        runtime_is_pinned(&context, &pin, async {
            reads.set(reads.get() + 1);
            Ok(status.clone())
        })
        .await
    );
    let mut foreign_home = pin;
    foreign_home.home_identity = "foreign".into();
    assert!(
        !runtime_is_pinned(&context, &foreign_home, async {
            reads.set(reads.get() + 1);
            Ok(status)
        })
        .await
    );
    assert!(
        !runtime_is_pinned(&context, &foreign_home, async {
            reads.set(reads.get() + 1);
            Err(AdapterError::Unavailable("provider offline".into()))
        })
        .await
    );
    assert_eq!(reads.get(), 3);
}
