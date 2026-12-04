//! Production startup tests on Tokio workers with a requested stack of 2 MiB
//! for `workspace_wait_requeues_after_concurrent_initial_credential_delivery`.
//! The selector's own Mongo fixture is built and advanced on a joined
//! large-stack thread against the setup runtime, so its futures need not be
//! `Send` and never touch a measured worker. The measured workers run only the
//! shipped Agent scheduler's task bodies: the discovery task,
//! `AgentScheduleWork::due`, and the slot task, `AgentScheduleWork::run_one`,
//! each composed as the scheduler composes it for `AgentWorker`. Inside the
//! slot the shipped attempt acquires receiver authority, claims StartAgent
//! and, after the takeover, runs `AgentOperationClaim::execute` with its
//! Phase B open under `FencedTimeoutGuard` and the startup publication
//! callback. Production tracing events inside those branches are the
//! debugger-free markers.
use super::*;
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
use layer2_core::agent_ownership::{AgentPlacementTarget, OwnershipCoordinator};
use layer2_core::diagnostic_context::DiagnosticContext;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{WorkAuthorityProtocol, MAX_PAGE_SIZE};

const FIXTURE_STACK: usize = 64 * 1024 * 1024;
const ATTEMPT: &str = "Agent work attempt completed";
const SCHEDULED: &str = "Agent scheduled work completed";
const CLAIMED: &str = "Claimed Agent startup";
const OPENED: &str = "Agent startup phase completed";
const VERIFIED: &str = "Agent open receipt verified";

/// Runs the witness body on a joined large-stack thread. Fixture futures are
/// polled there with `Runtime::block_on` on the setup runtime; only the
/// production task bodies are spawned onto the measured workers.
fn on_fixture_thread(body: fn()) {
    std::thread::Builder::new()
        .name("worker-stack-fixture-thread".into())
        .stack_size(FIXTURE_STACK)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

/// The selector's fixture: an admitted StartAgent with a queued first prompt,
/// waiting on a Provisioning parent whose initial credential is still pending
/// and on a Preparing Workspace, both on the renewable work-authority envelope.
async fn pending_initial_credential() -> (Fixture, Agent) {
    let mut fixture = Fixture::with_options(false, true).await;
    crate::store::agent_log_segments::startup_failure::tests::configure_funding(
        &fixture.admin.database(&fixture.database),
        &fixture.bootstrap.harness.workspace.owner,
    )
    .await;
    let protocol = Some(WorkAuthorityProtocol::RenewedV1);
    fixture.bootstrap.ready_parent.work.authority_protocol = protocol;
    fixture.bootstrap.ready_workspace.work.authority_protocol = protocol;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    let h = &fixture.bootstrap.harness;
    let mut booted = fixture.bootstrap.ready_parent.clone();
    booted.status = SandboxStatus::Provisioning;
    booted.credential.pending = booted.credential.current.take();
    booted.credential.delivered = false;
    let revision = h
        .store
        .get_sandbox(&waiting.sandbox_id)
        .await
        .unwrap()
        .unwrap()
        .revision;
    booted.revision = revision + 1;
    h.store.save_sandbox(revision, booted).await.unwrap();
    let mut preparing = h
        .store
        .get_workspace(&waiting.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let expected = preparing.revision;
    preparing.work.authority_protocol = protocol;
    preparing.revision += 1;
    h.store.save_workspace(expected, preparing).await.unwrap();
    let database = fixture.admin.database(&fixture.database);
    for (collection, id) in [
        ("sandboxes", waiting.sandbox_id.as_str()),
        ("workspaces", waiting.workspace_id.as_str()),
    ] {
        let row = database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_i64("document_schema_version").unwrap(), 3);
    }
    (fixture, waiting)
}

/// The member's dispatch routing over its current confirmed membership, as
/// the Agent Manager's shard router publishes it.
fn current_routing(coordinator: &Arc<OwnershipCoordinator>) -> DispatchRouting {
    let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
    router
        .replace_membership(
            &coordinator.subscribe_membership().borrow(),
            tokio::time::Instant::now(),
        )
        .unwrap();
    DispatchRouting::new(coordinator.clone(), router)
}

/// A queued slot candidate for `agent` under the current placement. Like a
/// discovered page entry it confers no authority; the slot claims afresh.
fn queued_candidate(routing: &DispatchRouting, agent: &Agent) -> ScopedCandidate<AgentId> {
    let view = routing
        .snapshot(tokio::time::Instant::now())
        .expect("a current placement");
    let scope = view.work_scope().expect("a local placement");
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
        sandbox_id: agent.sandbox_id.clone(),
        placement_revision: scope.placement_revision,
    };
    assert!(scope.accepts(&candidate));
    candidate
}

/// The scheduler's discovery task body: `AgentScheduleWork::due` scopes
/// `AgentWorker::due_work_in` for the scheduler.
async fn discovery(
    worker: Arc<AgentWorker>,
    routing: DispatchRouting,
) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
    let view = routing
        .snapshot(tokio::time::Instant::now())
        .expect("a current placement");
    let scope = view.work_scope().expect("a local placement");
    DiagnosticContext::background("scheduler")
        .scope(worker.due_work_in(SystemTime::now(), MAX_PAGE_SIZE, &scope))
        .await
}

struct Slot {
    what: &'static str,
    attempt: String,
    outcome: Result<ScheduleOutcome, SandboxStoreError>,
    entry: (String, Site),
}

/// One Agent slot as the shipped scheduler runs it. `fill_slots` spawns a
/// task that rechecks placement and awaits `AgentScheduleWork::run_one`,
/// which scopes `run_scheduled_outcome_in` for the Agent worker.
fn slot(
    workers: &Workers,
    what: &'static str,
    worker: Arc<AgentWorker>,
    routing: DispatchRouting,
    candidate: ScopedCandidate<AgentId>,
) -> Slot {
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&candidate.id));
    let id = attempt.id().to_string();
    let (outcome, entry) = on_workers(
        workers,
        what,
        Box::pin(async move {
            if !routing
                .snapshot(tokio::time::Instant::now())
                .and_then(|view| view.work_scope().map(|scope| scope.accepts(&candidate)))
                .unwrap_or(false)
            {
                return Ok(ScheduleOutcome::Idle);
            }
            DiagnosticContext::background("agent_worker")
                .scope(worker.run_scheduled_outcome_in(
                    &candidate,
                    SystemTime::now(),
                    &attempt,
                    &routing,
                ))
                .await
                .map_err(|failure| failure.into_compatibility())
        }),
    );
    Slot {
        what,
        attempt: id,
        outcome,
        entry,
    }
}

impl Slot {
    /// The slot's own timing events, emitted inside the measured task after
    /// its scoped claim ran.
    fn sites(&self, capture: &Capture, outcome: &str) -> Vec<(String, Site)> {
        let pairs = [("attempt_id", self.attempt.as_str()), ("outcome", outcome)];
        let attempts = capture.matching(ATTEMPT, &pairs);
        assert_eq!(attempts.len(), 1, "{}: {attempts:?}", self.what);
        assert!(
            attempts[0].fields.contains_key("claim_ms"),
            "{} did not reach its claim: {attempts:?}",
            self.what
        );
        let mut sites = vec![self.entry.clone()];
        sites.extend(capture.sites(self.what, ATTEMPT, &pairs));
        sites.extend(capture.sites(self.what, SCHEDULED, &pairs));
        sites
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
fn workspace_wait_requeue_and_startup_takeover_on_two_mib_scheduler_workers() {
    record_environment("startup-publication");
    on_fixture_thread(startup_witness);
}

fn startup_witness() {
    let setup = setup_runtime();
    let (fixture, waiting) = setup.block_on(pending_initial_credential());
    let h = &fixture.bootstrap.harness;
    let coordinator = fixture
        .coordinator
        .clone()
        .expect("scoped receiver ownership");
    h.backend.record_receiver_observations();
    let (authority, admitted, requests_before, logs_before) = setup.block_on(async {
        let authority = coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: waiting.id.clone(),
                sandbox_id: waiting.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        let admitted = h.stored(&waiting.id).await;
        let requests = h.backend.requests().await.len();
        let logs = h.store.agent_log(&waiting.id, 0, 100).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. }))
                .count(),
            0,
            "ConversationOpened must be absent from the pre-Open log",
        );
        (authority, admitted, requests, logs)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = h.worker.clone();
    let mut sites = Vec::new();

    // Discovery withholds a Provisioning parent, so these slots run queued
    // candidates, as after an earlier page. Each defers without effects.
    let routing = current_routing(&coordinator);
    let queued = queued_candidate(&routing, &waiting);
    let plain = slot(
        &workers,
        "b-wait",
        worker.clone(),
        routing.clone(),
        queued.clone(),
    );
    assert_eq!(plain.outcome, Ok(ScheduleOutcome::Idle));
    sites.extend(plain.sites(&capture, "idle"));
    // The parent's initial credential is delivered while the slot's claim
    // reads it, from the claim's own Mongo command.
    *fixture.trace.deliver_initial_credential.lock().unwrap() = Some(waiting.sandbox_id.clone());
    let delivered = slot(&workers, "b-wait-delivery", worker.clone(), routing, queued);
    assert_eq!(delivered.outcome, Ok(ScheduleOutcome::Idle));
    assert!(
        fixture
            .trace
            .deliver_initial_credential
            .lock()
            .unwrap()
            .is_none(),
        "the credential was delivered during the measured claim"
    );
    sites.extend(delivered.sites(&capture, "idle"));
    setup.block_on(async {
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
    });

    // An earlier slot claimed the ready startup and lost its process, so its
    // claim is never executed. The live membership loop renews the member.
    let original = setup.block_on(async {
        fixture.bootstrap.ready().await;
        let original = authority
            .run(fixture.claim_startup(&waiting, None))
            .await
            .unwrap()
            .unwrap_or_else(|error| panic!("startup claim failed: {}", error.store_error))
            .expect("the ready startup is claimable");
        assert_eq!(original.lease.op_fence, admitted.operation_fence());
        tokio::time::sleep(ActiveOpLease::LEASE_DURATION).await;
        coordinator.maintain().await.unwrap();
        original
    });
    let fence = original.lease.op_fence + 1;
    let routing = current_routing(&coordinator);
    let (discovered, entry) = on_workers(
        &workers,
        "b-discovery",
        Box::pin(discovery(worker.clone(), routing.clone())),
    );
    sites.push(entry);
    let candidate = discovered
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.id == waiting.id)
        .expect("discovery offers the expired startup claim");
    let takeover = slot(&workers, "b-takeover", worker, routing, candidate);
    assert_eq!(takeover.outcome, Ok(ScheduleOutcome::Completed));
    sites.extend(takeover.sites(&capture, "completed"));
    let agent_id = waiting.id.to_string();
    let written = fence.to_string();
    sites.extend(capture.sites(
        "b-takeover",
        CLAIMED,
        &[("agent_id", agent_id.as_str()), ("fence", written.as_str())],
    ));
    sites.extend(capture.sites(
        "b-takeover",
        OPENED,
        &[("agent_id", agent_id.as_str()), ("phase", "open_runtime")],
    ));
    sites.extend(capture.sites("b-takeover", VERIFIED, &[("write_fence", written.as_str())]));

    setup.block_on(async {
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
        let opens = h.backend.open_agent_complete_observations();
        let [open] = opens.as_slice() else {
            panic!("expected one receiver Open, observed {}", opens.len());
        };
        assert_eq!(open.request.authority_fence, fence);
        assert_eq!(open.request.request.resources.base, tree.base_commit);
        eprintln!(
            "worker-stack startup-publication published agent={} original_fence={} fence={fence}",
            waiting.id, original.lease.op_fence
        );
        fixture.cleanup().await;
    });
    workers.verify(sites);
}
