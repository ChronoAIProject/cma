#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_wait_requeues_after_concurrent_initial_credential_delivery() {
    let (fixture, waiting, authority) = credential_wait_setup().await;
    let baseline = credential_wait_deferral(&fixture, &waiting, &authority).await;
    credential_wait_startup(&fixture, &waiting, &authority, baseline).await;
    fixture.cleanup().await;
}

type CredentialWaitAuthority = Arc<layer2_core::agent_ownership::Authority>;

type CredentialWaitStoreClaim = Result<Option<AgentStartupClaim>, AgentWorkClaimError>;

/// The admitted Agent, backend request count and Agent log observed before the
/// deferred claims.
type CredentialWaitBaseline = (Agent, usize, Vec<layer2_core::sandbox::AgentLogEntry>);

// Each phase is allocated by a synchronous constructor. An async caller that
// boxes a child still reserves the child's construction temporary in its own
// debug poll frame, so the scenario holds only pointers and each phase's poll
// frame returns before the next phase starts.
fn credential_wait_setup(
) -> futures_util::future::LocalBoxFuture<'static, (Fixture, Agent, CredentialWaitAuthority)> {
    Box::pin(credential_wait_setup_phase())
}

fn credential_wait_deferral<'a>(
    fixture: &'a Fixture,
    waiting: &'a Agent,
    authority: &'a CredentialWaitAuthority,
) -> futures_util::future::LocalBoxFuture<'a, CredentialWaitBaseline> {
    Box::pin(credential_wait_deferral_phase(fixture, waiting, authority))
}

fn credential_wait_startup<'a>(
    fixture: &'a Fixture,
    waiting: &'a Agent,
    authority: &'a CredentialWaitAuthority,
    baseline: CredentialWaitBaseline,
) -> futures_util::future::LocalBoxFuture<'a, ()> {
    Box::pin(credential_wait_startup_phase(
        fixture, waiting, authority, baseline,
    ))
}

/// The scoped startup claim, run under the Agent's ownership authority.
fn credential_wait_claim<'a>(
    fixture: &'a Fixture,
    waiting: &'a Agent,
    authority: &'a CredentialWaitAuthority,
) -> futures_util::future::LocalBoxFuture<'a, Option<AgentStartupClaim>> {
    Box::pin(credential_wait_claim_under(fixture, waiting, authority))
}

// The claim is allocated before the authority scope takes it by value.
fn credential_wait_store_claim<'a>(
    fixture: &'a Fixture,
    waiting: &'a Agent,
) -> futures_util::future::LocalBoxFuture<'a, CredentialWaitStoreClaim> {
    Box::pin(fixture.claim_startup(waiting, None))
}

fn credential_wait_numbered_startup<'a>(
    worker: &'a AgentWorker,
    next: AgentStartupClaim,
    authority: &'a CredentialWaitAuthority,
) -> futures_util::future::LocalBoxFuture<
    'a,
    Result<
        crate::sandbox::worker::fenced_timeout::Outcome,
        crate::sandbox::worker::fenced_timeout::ExecError,
    >,
> {
    Box::pin(worker.execute_numbered_startup_for_test(next, authority))
}

async fn credential_wait_claim_under(
    fixture: &Fixture,
    waiting: &Agent,
    authority: &CredentialWaitAuthority,
) -> Option<AgentStartupClaim> {
    authority
        .run(credential_wait_store_claim(fixture, waiting))
        .await
        .unwrap()
        .unwrap_or_else(|error| panic!("startup claim failed: {}", error.store_error))
}

async fn credential_wait_setup_phase() -> (Fixture, Agent, CredentialWaitAuthority) {
    use layer2_core::agent_ownership::AgentPlacementTarget;

    let fixture = Fixture::with_options(false, true).await;
    crate::store::agent_log_segments::startup_failure::tests::configure_funding(
        &fixture.admin.database(&fixture.database),
        &fixture.bootstrap.harness.workspace.owner,
    )
    .await;
    let (fixture, waiting) = pending_initial_credential_in(fixture).await;
    let h = &fixture.bootstrap.harness;
    h.backend.record_receiver_observations();
    let authority = fixture
        .coordinator
        .as_ref()
        .unwrap()
        .acquire_target(&AgentPlacementTarget {
            agent_id: waiting.id.clone(),
            sandbox_id: waiting.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    (fixture, waiting, authority)
}

/// The two claims before the parent is Ready defer without effects.
async fn credential_wait_deferral_phase(
    fixture: &Fixture,
    waiting: &Agent,
    authority: &CredentialWaitAuthority,
) -> CredentialWaitBaseline {
    let h = &fixture.bootstrap.harness;
    let claim = || credential_wait_claim(fixture, waiting, authority);
    let admitted = h.stored(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    let logs_before = h.store.agent_log(&waiting.id, 0, 100).await.unwrap();
    assert_eq!(
        logs_before
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. }))
            .count(),
        0,
        "ConversationOpened must be absent from the pre-Open log",
    );
    assert!(claim().await.is_none());
    *fixture.trace.deliver_initial_credential.lock().unwrap() = Some(waiting.sandbox_id.clone());
    assert!(claim().await.is_none());
    assert!(fixture
        .trace
        .deliver_initial_credential
        .lock()
        .unwrap()
        .is_none());
    let parent = h
        .store
        .get_sandbox(&waiting.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert!(parent.credential.delivered);
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    assert!(parent.credential.current.is_some());
    assert!(parent.credential.pending.is_none());
    assert_eq!(
        h.store
            .get_workspace(&waiting.workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Preparing
    );
    let deferred = h.stored(&waiting.id).await;
    assert_eq!(deferred, admitted);
    assert_eq!(deferred.status, AgentStatus::Starting);
    assert_eq!(
        deferred.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StartAgent)
    );
    assert!(deferred.has_no_runtime_effects());
    assert!(deferred.work.lease.is_none());
    assert_eq!(
        deferred.conversation.first_message,
        waiting.conversation.first_message
    );
    assert_eq!(h.backend.requests().await.len(), requests_before);
    assert_eq!(
        h.store.agent_log(&waiting.id, 0, 100).await.unwrap(),
        logs_before
    );
    (admitted, requests_before, logs_before)
}

/// Ready parents, the expired-lease takeover and the numbered startup.
async fn credential_wait_startup_phase(
    fixture: &Fixture,
    waiting: &Agent,
    authority: &CredentialWaitAuthority,
    (admitted, requests_before, logs_before): CredentialWaitBaseline,
) {
    use crate::sandbox::worker::fenced_timeout::Outcome;
    use layer2_core::sandbox::lifecycle::ActiveOpLease;

    let h = &fixture.bootstrap.harness;
    let claim = || credential_wait_claim(fixture, waiting, authority);
    fixture.bootstrap.ready().await;
    let original = claim().await.unwrap();
    assert_eq!(original.lease.op_fence, admitted.operation_fence());
    assert!(claim().await.is_none());
    tokio::time::sleep(ActiveOpLease::LEASE_DURATION).await;
    let next = claim().await.unwrap();
    assert_eq!(next.lease.op_id, original.lease.op_id);
    assert_eq!(next.lease.op_fence, original.lease.op_fence + 1);
    assert_eq!(
        next.lease.originating_fence(),
        original.lease.originating_fence()
    );
    assert_eq!(
        authority
            .run(h.store.startup_custody(&original, None))
            .await
            .unwrap()
            .unwrap(),
        None
    );
    let before_open = h.stored(&waiting.id).await;
    assert_eq!(before_open.status, AgentStatus::Starting);
    assert_eq!(before_open.operation_lease(), Some(&next.lease));
    assert!(before_open.has_no_runtime_effects());
    assert!(before_open.work.lease.is_none());
    assert!(before_open.work.original_open.is_none());
    assert_eq!(
        before_open.conversation.first_message,
        waiting.conversation.first_message
    );
    let reserved_tree = h
        .store
        .get_worktree(&waiting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reserved_tree.status, WorktreeStatus::Creating);
    // Numbered Ready publication binds the verified Open base and advances the
    // Worktree together. The claim captures the resolved Workspace base.
    assert!(reserved_tree.base_commit.is_empty());
    assert_eq!(reserved_tree, next.worktree);
    assert_eq!(
        next.workspace.resolved_commit,
        fixture.bootstrap.ready_workspace.resolved_commit
    );
    assert_eq!(
        h.store.agent_log(&waiting.id, 0, 100).await.unwrap(),
        logs_before
    );
    assert_eq!(h.backend.requests().await.len(), requests_before);
    assert!(h.backend.open_agent_complete_observations().is_empty());
    let fence = next.lease.op_fence;
    assert_eq!(
        credential_wait_numbered_startup(&h.worker, next, authority)
            .await
            .unwrap(),
        Outcome::Published
    );
    let workspace = h
        .store
        .get_workspace(&waiting.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let started = h.stored(&waiting.id).await;
    assert_eq!(started.status, AgentStatus::Ready);
    assert_eq!(started.operation_fence(), fence);
    assert_eq!(started.worktree_id, waiting.worktree_id);
    let tree = h
        .store
        .get_worktree(&waiting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Ready);
    assert_eq!(
        Some(&tree.base_commit),
        fixture.bootstrap.ready_workspace.resolved_commit.as_ref()
    );
    assert_eq!(Some(&tree.base_commit), workspace.resolved_commit.as_ref());
    let opens = h.backend.open_agent_complete_observations();
    let [open] = opens.as_slice() else {
        panic!("expected one receiver Open, observed {}", opens.len());
    };
    assert_eq!(open.request.authority_fence, fence);
    assert_eq!(open.request.request.resources.base, tree.base_commit);
}
