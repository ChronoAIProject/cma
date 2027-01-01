use cma_sandbox_ops::agent_worker::scoped_control_rules::{
    scoped_agent_control_claim_matches, scoped_agent_control_slot_matches, stop_delete_cutoff,
    stop_delete_parent_action, AgentControlKind, AgentControlLineage, StopDeleteParent,
};

#[test]
fn control_claim_binds_original_lineage_and_intent() {
    use AgentControlKind::{Delete, Restart, Stop};
    let live = |owner, status| AgentControlLineage {
        owner,
        sandbox: "sandbox",
        workspace: "workspace",
        worktree: "tree",
        status,
    };
    for (kind, status) in [
        (Stop, "stopping"),
        (Restart, "restarting"),
        (Delete, "deleting"),
    ] {
        assert!(scoped_agent_control_claim_matches(
            live("owner", status),
            live("owner", status),
            kind,
        ));
        assert!(!scoped_agent_control_claim_matches(
            live("other", status),
            live("owner", status),
            kind,
        ));
    }
    assert!(!scoped_agent_control_claim_matches(
        live("owner", "stopping"),
        live("owner", "stopping"),
        Restart,
    ));
}

#[test]
fn executing_control_requires_its_exact_slot_and_fence() {
    assert!(scoped_agent_control_slot_matches(
        "agent", "agent", 3, 3, true
    ));
    assert!(!scoped_agent_control_slot_matches(
        "other", "agent", 3, 3, true
    ));
    assert!(!scoped_agent_control_slot_matches(
        "agent", "agent", 3, 2, true
    ));
    assert!(!scoped_agent_control_slot_matches(
        "agent", "agent", 3, 3, false
    ));
}

#[test]
fn stop_and_delete_use_their_own_parent_authority() {
    use AgentControlKind::{Delete, Stop};
    use StopDeleteParent::{AwaitQuiescence, Dispatch, Superseded};

    assert_eq!(
        stop_delete_parent_action(Stop, "removing", "provisioning"),
        Dispatch
    );
    assert_eq!(
        stop_delete_parent_action(Stop, "preparing", "paused"),
        Superseded
    );
    assert_eq!(
        stop_delete_parent_action(Stop, "ready", "paused"),
        AwaitQuiescence
    );
    assert_eq!(
        stop_delete_parent_action(Delete, "preparing", "active"),
        Dispatch
    );
    assert_eq!(
        stop_delete_parent_action(Delete, "ready", "provisioning"),
        AwaitQuiescence
    );
}

#[test]
fn numbered_control_preserves_the_original_cutoff_boundary() {
    assert_eq!(stop_delete_cutoff(true, 6, 7, 5), 7);
    assert_eq!(stop_delete_cutoff(true, 7, 7, 9), 9);
    assert_eq!(stop_delete_cutoff(false, 6, 7, 9), 9);
}

#[test]
fn control_targets_only_the_bound_runtime_and_worktree() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_agent_control_context_matches, scoped_agent_control_home_matches,
        AgentControlContext, AgentControlTarget,
    };

    let expected = || AgentControlTarget {
        runtime: "runtime",
        boot: "boot",
        generation: 4,
        workspace_name: "workspace",
        worktree_name: "tree",
        agent: "agent",
    };
    let observed = |boot, generation, slot| AgentControlContext {
        runtime: Some(("runtime", boot, generation)),
        workspace_name: "workspace",
        worktree_name: "tree",
        agent: slot,
    };
    assert!(scoped_agent_control_context_matches(
        expected(),
        observed(Some("boot"), Some(4), Some("agent")),
    ));
    for changed in [
        observed(Some("other-boot"), Some(4), Some("agent")),
        observed(Some("boot"), Some(3), Some("agent")),
        observed(Some("boot"), Some(4), None),
    ] {
        assert!(!scoped_agent_control_context_matches(expected(), changed));
    }
    assert!(scoped_agent_control_home_matches("home", Some("home")));
    assert!(!scoped_agent_control_home_matches("home", Some("other")));
    assert!(!scoped_agent_control_home_matches("home", None));
}

#[test]
fn binding_requires_runtime_then_original_home() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_control_binding, scoped_control_retained_binding, AgentControlBinding,
        AgentControlContext, AgentControlTarget,
    };

    let check = |runtime, home| {
        scoped_control_binding(
            &AgentControlTarget {
                runtime: "runtime",
                boot: "boot",
                generation: 3,
                workspace_name: "workspace",
                worktree_name: "worktree",
                agent: "agent",
            },
            &AgentControlContext {
                runtime: Some((runtime, Some("boot"), Some(3))),
                workspace_name: "workspace",
                worktree_name: "worktree",
                agent: Some("agent"),
            },
            "home",
            home,
        )
    };
    assert_eq!(check("foreign", None), AgentControlBinding::Refused);
    assert_eq!(
        check("foreign", Some(Some("home"))),
        AgentControlBinding::Refused
    );
    assert_eq!(check("runtime", None), AgentControlBinding::ReadHome);
    assert_eq!(check("runtime", Some(None)), AgentControlBinding::Refused);
    assert_eq!(
        check("runtime", Some(Some("foreign"))),
        AgentControlBinding::Refused
    );
    assert_eq!(
        check("runtime", Some(Some("home"))),
        AgentControlBinding::Matched
    );
    let target = AgentControlTarget {
        runtime: "runtime",
        boot: "boot",
        generation: 3,
        workspace_name: "workspace",
        worktree_name: "worktree",
        agent: "agent",
    };
    let mut actual = AgentControlContext {
        runtime: Some(("foreign", Some("boot"), Some(3))),
        workspace_name: "workspace",
        worktree_name: "worktree",
        agent: Some("agent"),
    };
    assert!(!scoped_control_retained_binding(
        &target,
        &actual,
        "home",
        || {
            panic!("a foreign runtime must not read Home");
        }
    ));
    actual.runtime = Some(("runtime", Some("boot"), Some(3)));
    let reads = std::cell::Cell::new(0);
    assert!(scoped_control_retained_binding(
        &target,
        &actual,
        "home",
        || {
            reads.set(reads.get() + 1);
            Some("home".into())
        }
    ));
    assert_eq!(reads.get(), 1);
}

#[test]
fn restart_route_keeps_fencing_and_cutoff_order() {
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_restart_route, ScopedAgentControlRoute,
    };
    use ScopedAgentControlRoute::*;

    let restart = |phase, now| scoped_restart_route(MajorOpKind::RestartAgent, phase, now, 100, 10);
    assert_eq!(
        restart(OpExecPhase::FencingRollback, None),
        ExistingRestartRollback
    );
    assert_eq!(
        restart(OpExecPhase::FencingRollback, Some(200)),
        ExistingRestartRollback
    );
    assert_eq!(restart(OpExecPhase::Executing, None), ReadRestartClock);
    assert_eq!(restart(OpExecPhase::Executing, Some(89)), Restart);
    assert_eq!(
        restart(OpExecPhase::Executing, Some(90)),
        ReserveRestartRollback
    );
    assert_eq!(
        restart(OpExecPhase::Executing, Some(91)),
        ReserveRestartRollback
    );
    assert_eq!(
        scoped_restart_route(
            MajorOpKind::StopAgent,
            OpExecPhase::Executing,
            Some(90),
            100,
            10
        ),
        StopOrDelete
    );
    assert_eq!(
        scoped_restart_route(
            MajorOpKind::DeleteAgent,
            OpExecPhase::Executing,
            None,
            100,
            10
        ),
        StopOrDelete
    );
}

#[test]
fn restart_rollback_bounds_reservation_and_stop() {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use cma_sandbox_ops::agent_worker::restart_rules::{
        restart_reservation_retry, restart_stop_window, RestartReservationRetry, RestartStopWindow,
    };

    let route = |cause, superseded, clock| {
        restart_reservation_retry(cause, superseded, 10_000, 4_000, clock)
    };
    assert_eq!(
        route(RollbackCause::Deadline, true, None),
        RestartReservationRetry::ReadStoreClock
    );
    assert_eq!(
        route(RollbackCause::Deadline, false, None),
        RestartReservationRetry::Return
    );
    assert_eq!(
        route(RollbackCause::EffectRefused, true, None),
        RestartReservationRetry::Return
    );
    for (server_now, expected) in [
        (3_999, RestartReservationRetry::Return),
        (4_000, RestartReservationRetry::Wait(2_001)),
        (5_999, RestartReservationRetry::Wait(2)),
        (6_000, RestartReservationRetry::Return),
        (6_001, RestartReservationRetry::Return),
    ] {
        assert_eq!(
            route(RollbackCause::Deadline, true, Some(server_now)),
            expected
        );
    }

    assert_eq!(
        restart_stop_window(101, 101, 0),
        RestartStopWindow::AwaitQuiescence
    );
    assert_eq!(
        restart_stop_window(101, 100, 1_000_000),
        RestartStopWindow::Custody(1)
    );
    assert_eq!(
        restart_stop_window(101, 100, 999_999),
        RestartStopWindow::Configured
    );
    assert_eq!(
        restart_stop_window(i64::MAX, i64::MIN, u128::MAX),
        RestartStopWindow::Custody(i64::MAX as u64)
    );
}

#[tokio::test(start_paused = true)]
async fn restart_rollback_replays_one_deadline_reservation_and_settles() {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome, RollbackCause};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::agent_worker::{
        restart_rollback::{
            execute_restart_rollback, reserve_restart_rollback, RestartRollbackPort,
        },
        restart_rules::{
            restart_rollback_reservation, restart_rollback_stop_result, RestartRollbackStop,
        },
        support::AgentContext,
    };
    use layer2_core::{
        agent_ownership::TrackedLifecycleLease,
        sandbox::{store::AgentRestartSource, Agent, SandboxStoreError, Worktree, WorktreeStatus},
    };
    use layer3_adapter::{
        wire::v4::{StopAgentReceipt, StopAgentRequest, StopAgentResponse},
        AdapterError, RuntimeHandle,
    };

    struct Record {
        calls: Mutex<Vec<&'static str>>,
        reservations: Mutex<VecDeque<Confirmed<Option<ActiveOpLease>>>>,
        source: AgentRestartSource,
        context: AgentContext,
        rollback: ActiveOpLease,
        wall: i64,
        rejected: bool,
    }

    #[async_trait::async_trait]
    impl RestartRollbackPort for Record {
        type Receipt = StopAgentResponse;

        async fn reserve(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
            cause: Option<RollbackCause>,
        ) -> Result<Confirmed<Option<ActiveOpLease>>, SandboxStoreError> {
            assert_eq!(agent.id.as_str(), "agent");
            match cause {
                Some(RollbackCause::Deadline) => {
                    self.calls.lock().unwrap().push("reserve");
                    assert_eq!(lease.phase, OpExecPhase::Executing);
                }
                None => {
                    self.calls.lock().unwrap().push("resume reserve");
                    assert_eq!(lease, &self.rollback);
                }
                _ => panic!("wrong reservation cause"),
            }
            Ok(self.reservations.lock().unwrap().pop_front().unwrap())
        }

        async fn server_now(&self) -> Result<i64, SandboxStoreError> {
            self.calls.lock().unwrap().push("server clock");
            Ok(4_000)
        }

        fn track(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
        ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()> {
            assert_eq!(agent.operation_lease(), Some(&self.rollback));
            assert_eq!(lease, &self.rollback);
            self.calls.lock().unwrap().push("track");
            Ok(None)
        }

        async fn source(
            &self,
            _: &Agent,
            lease: &ActiveOpLease,
        ) -> Result<AgentRestartSource, SandboxStoreError> {
            assert_eq!(lease, &self.rollback);
            self.calls.lock().unwrap().push("source");
            Ok(self.source.clone())
        }

        async fn context(&self, _: &Agent) -> Result<AgentContext, SandboxStoreError> {
            self.calls.lock().unwrap().push("context");
            Ok(AgentContext {
                sandbox: self.context.sandbox.clone(),
                workspace: self.context.workspace.clone(),
                worktree: self.context.worktree.clone(),
                runtime: self.context.runtime.clone(),
                runtime_status: None,
            })
        }

        fn wall_now(&self) -> Result<i64, SandboxStoreError> {
            self.calls.lock().unwrap().push("wall clock");
            Ok(self.wall)
        }

        fn confirm(
            &self,
            _: Option<&TrackedLifecycleLease>,
            lease: &ActiveOpLease,
        ) -> Result<ActiveOpLease, SandboxStoreError> {
            self.calls.lock().unwrap().push("confirm");
            assert_eq!(lease, &self.rollback);
            Ok(lease.clone())
        }

        async fn stop(
            &self,
            runtime: &RuntimeHandle,
            request: &StopAgentRequest,
        ) -> layer3_adapter::Result<StopAgentResponse> {
            assert_eq!(runtime, &self.context.runtime);
            assert_eq!(request.authority_fence, self.rollback.op_fence + 1);
            assert_eq!(
                request.provenance.as_ref().unwrap().runtime.boot_id,
                self.source.runtime().boot_id
            );
            self.calls.lock().unwrap().push("stop");
            if self.rejected {
                return Err(AdapterError::StaleFence { current_fence: 91 });
            }
            Ok(StopAgentResponse::new(
                request.authority_fence,
                StopAgentReceipt {
                    rt_op_id: request.request.rt_op_id.clone(),
                    slot: request.request.slot.clone(),
                    live_processes: 0,
                },
            ))
        }

        fn note_waiting(&self, _: &Agent, _: &ActiveOpLease, _: Option<AdapterError>) {
            panic!("rollback did not time out or receive a retryable refusal")
        }

        fn prove(
            &self,
            request: &StopAgentRequest,
            response: StopAgentResponse,
        ) -> Result<StopAgentResponse, SandboxStoreError> {
            assert_eq!(request.request.rt_op_id, response.receipt.rt_op_id);
            self.calls.lock().unwrap().push("prove");
            Ok(response)
        }

        async fn finish(
            &self,
            _: &Agent,
            lease: &ActiveOpLease,
            receipt: &StopAgentResponse,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            self.calls.lock().unwrap().push("finish");
            assert_eq!(lease, &self.rollback);
            assert_eq!(receipt.authority_fence, lease.op_fence + 1);
            Ok(Confirmed::Applied(()))
        }
    }

    let (sandbox, process) = super::runtime_authority_fixture();
    let mut agent = super::skill_cases::fixture_agent();
    agent.sandbox_id = sandbox.id.clone();
    let workspace = super::worker_custody::workspace_fixture(&sandbox);
    let source = super::worker_custody::restart_source(&process);
    let mut original = ActiveOpLease::successor(
        None,
        "rollback".into(),
        MajorOpKind::RestartAgent,
        "member".into(),
        1,
    )
    .unwrap();
    original.deadline_at_ms = 10_000;
    let mut rollback = original.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    rollback.lease_until_ms = 11_000;
    let mut port = Record {
        calls: Mutex::new(vec![]),
        reservations: Mutex::new(VecDeque::from([
            Confirmed::Superseded,
            Confirmed::Applied(Some(rollback.clone())),
        ])),
        source,
        context: AgentContext {
            runtime: RuntimeHandle::new(sandbox.runtime.as_ref().unwrap().runtime_id.as_str()),
            worktree: Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: workspace.id.clone(),
                sandbox_id: sandbox.id.clone(),
                owner: agent.owner.clone(),
                name: "wt-1".into(),
                path: "path".into(),
                branch: "branch".into(),
                base_commit: "base".into(),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 4,
            },
            sandbox,
            workspace,
            runtime_status: None,
        },
        rollback: rollback.clone(),
        wall: 10_000,
        rejected: false,
    };
    let start = tokio::time::Instant::now();
    let outcome = reserve_restart_rollback(
        &port,
        &agent,
        &original,
        RollbackCause::Deadline,
        None,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(outcome, Outcome::RolledBack);
    assert_eq!(start.elapsed(), Duration::from_millis(2_001));
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "reserve",
            "server clock",
            "reserve",
            "track",
            "source",
            "context",
            "wall clock",
            "confirm",
            "stop",
            "prove",
            "confirm",
            "finish",
        ]
    );

    port.calls.lock().unwrap().clear();
    port.reservations
        .lock()
        .unwrap()
        .push_back(Confirmed::Applied(None));
    port.rejected = true;
    agent.hydrate_operation_lease(Some(rollback.clone()));
    let outcome = execute_restart_rollback(
        &port,
        &agent,
        &rollback,
        Some((&port.context, &port.source)),
        true,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(outcome, Outcome::StaleFence);
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "track",
            "confirm",
            "resume reserve",
            "wall clock",
            "confirm",
            "stop",
        ]
    );

    assert_eq!(
        restart_rollback_reservation(Confirmed::Replayed(Some(12))),
        Ok(Some(12))
    );
    assert_eq!(
        restart_rollback_reservation(Confirmed::<Option<u64>>::Superseded),
        Err(Outcome::Superseded)
    );
    assert_eq!(
        restart_rollback_reservation(Confirmed::<Option<u64>>::StaleFence),
        Err(Outcome::StaleFence)
    );
    assert!(matches!(
        restart_rollback_stop_result::<u64, _>(Some(Err(Some("retry")))),
        RestartRollbackStop::Pending(Some("retry"))
    ));
    assert!(matches!(
        restart_rollback_stop_result::<u64, &str>(None),
        RestartRollbackStop::Pending(None)
    ));
}

#[test]
fn claim_requires_ordinary_work_and_original_runtime() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_control_claim_read, scoped_control_claim_runtime,
    };

    assert!(scoped_control_claim_read(None));
    assert!(!scoped_control_claim_read(Some(0)));
    assert!(!scoped_control_claim_read(Some(17)));
    assert_eq!(scoped_control_claim_runtime(None), None);
    assert_eq!(
        scoped_control_claim_runtime(Some(("handle", Some(17), Some("boot")))),
        Some(("handle", 17, "boot"))
    );
    for unqualified in [
        ("handle", None, Some("boot")),
        ("handle", Some(0), Some("boot")),
        ("handle", Some(17), None),
        ("handle", Some(17), Some("")),
    ] {
        assert_eq!(scoped_control_claim_runtime(Some(unqualified)), None);
    }
}

#[test]
fn control_confirmation_binds_original_owner_before_readback() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_control_confirmation, ScopedControlConfirmation,
    };
    let observe = |owner, confirmed| {
        scoped_control_confirmation(Some("agent"), "member", 2, owner, confirmed)
    };
    assert_eq!(
        scoped_control_confirmation(None, "member", 2, Some(("agent", "member", 2)), Some(true)),
        ScopedControlConfirmation::Superseded,
    );
    for foreign in [
        None,
        Some(("other", "member", 2)),
        Some(("agent", "other", 2)),
        Some(("agent", "member", 1)),
    ] {
        assert_eq!(
            observe(foreign, Some(true)),
            ScopedControlConfirmation::StaleFence
        );
    }
    let owner = Some(("agent", "member", 2));
    assert_eq!(
        observe(owner, None),
        ScopedControlConfirmation::ReadStore("agent")
    );
    assert_eq!(
        observe(owner, Some(true)),
        ScopedControlConfirmation::Applied
    );
    assert_eq!(
        observe(owner, Some(false)),
        ScopedControlConfirmation::Superseded
    );
}
