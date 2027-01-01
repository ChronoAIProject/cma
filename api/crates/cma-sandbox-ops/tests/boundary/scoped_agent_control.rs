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

#[tokio::test]
async fn control_retry_preserves_custody_and_tail_order() {
    use std::{
        sync::Mutex,
        time::{Duration, SystemTime},
    };

    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::agent_worker::control_retry::{
        run_control_retry, ControlRetryConfig, ControlRetryPort,
    };
    use layer2_core::{
        sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentStatus},
        AgentId,
    };
    use layer3_adapter::AdapterError;

    struct Recorder {
        observed: Option<Agent>,
        tail: AgentLogEntry,
        tail_unavailable: bool,
        write_result: Confirmed<()>,
        delay: Duration,
        calls: Mutex<Vec<&'static str>>,
    }

    impl ControlRetryPort for Recorder {
        async fn read_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
            assert_eq!(*id, self.tail.agent_id);
            self.calls.lock().unwrap().push("agent");
            Ok(self.observed.clone())
        }

        async fn read_tail(
            &self,
            id: &AgentId,
            sequence: u64,
        ) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
            assert_eq!(*id, self.tail.agent_id);
            assert_eq!(sequence, self.tail.seq);
            self.calls.lock().unwrap().push("tail");
            if self.tail_unavailable {
                return Err(SandboxStoreError::Unavailable("tail unavailable".into()));
            }
            Ok(Some(self.tail.clone()))
        }

        async fn write_retry(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
            tail: Option<&AgentLogEntry>,
            failure_class: &str,
            delay: Duration,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            self.calls.lock().unwrap().push("write");
            let observed = self.observed.as_ref().unwrap();
            assert_eq!(agent, observed);
            assert_eq!(Some(lease), observed.operation_lease());
            assert_eq!(tail, Some(&self.tail));
            assert_eq!(failure_class, "agent_cleanup_unavailable");
            assert_eq!(delay, self.delay);
            Ok(self.write_result)
        }
    }

    for (kind, status, delay) in [
        (
            MajorOpKind::StopAgent,
            AgentStatus::Stopping,
            Duration::from_secs(1),
        ),
        (
            MajorOpKind::DeleteAgent,
            AgentStatus::Deleting,
            Duration::from_millis(4250),
        ),
    ] {
        let mut claimed = super::retained_agent_fixture::agent_fixture();
        claimed.status = status;
        let lease =
            ActiveOpLease::successor(None, "control".into(), kind, "member".into(), 1).unwrap();
        claimed.hydrate_operation_lease(Some(lease.clone()));
        let mut current = claimed.clone();
        let mut renewed = lease.clone();
        renewed.lease_until_ms += 2000;
        assert!(renewed.renews(&lease));
        current.hydrate_operation_lease(Some(renewed));
        current.revision += 1;
        current.conversation.last_seq += 1;

        let mut newer = current.clone();
        newer.hydrate_operation_fence(lease.op_fence + 1);
        let mut changed = current.clone();
        changed.worktree_id.0.push_str("-changed");
        let tail = AgentLogEntry {
            agent_id: claimed.id.clone(),
            seq: current.conversation.last_seq,
            appended_at: claimed.updated_at.clone(),
            kind: AgentLogKind::OwnerMessage {
                content: "recorded".into(),
            },
        };

        for (observed, unavailable, write_result, now_ms, expected, calls) in [
            (
                None,
                false,
                Confirmed::Applied(()),
                2,
                Some(Outcome::Superseded),
                &["agent"][..],
            ),
            (
                Some(newer),
                false,
                Confirmed::Applied(()),
                2,
                Some(Outcome::StaleFence),
                &["agent"][..],
            ),
            (
                Some(changed),
                false,
                Confirmed::Applied(()),
                2,
                Some(Outcome::Superseded),
                &["agent", "clock"][..],
            ),
            (
                Some(current.clone()),
                false,
                Confirmed::Applied(()),
                lease.lease_until_ms + 2000,
                Some(Outcome::Superseded),
                &["agent", "clock"][..],
            ),
            (
                Some(current.clone()),
                true,
                Confirmed::Applied(()),
                2,
                None,
                &["agent", "clock", "tail"][..],
            ),
            (
                Some(current.clone()),
                false,
                Confirmed::Applied(()),
                2,
                Some(Outcome::RetryScheduled),
                &["agent", "clock", "tail", "write"][..],
            ),
            (
                Some(current.clone()),
                false,
                Confirmed::StaleFence,
                2,
                Some(Outcome::StaleFence),
                &["agent", "clock", "tail", "write"][..],
            ),
            (
                Some(current.clone()),
                false,
                Confirmed::Superseded,
                2,
                Some(Outcome::Superseded),
                &["agent", "clock", "tail", "write"][..],
            ),
        ] {
            let recorder = Recorder {
                observed,
                tail: tail.clone(),
                tail_unavailable: unavailable,
                write_result,
                delay,
                calls: Mutex::new(vec![]),
            };
            let request = run_control_retry(
                &recorder,
                &claimed,
                &lease,
                AdapterError::Unavailable("retry after fixture refusal".into()),
                ControlRetryConfig {
                    delay: Duration::from_millis(4250),
                    policy_enabled: false,
                },
                || {
                    recorder.calls.lock().unwrap().push("clock");
                    SystemTime::UNIX_EPOCH + Duration::from_millis(now_ms as u64)
                },
            );
            // The application dispatches this future across an async trait boundary.
            fn require_send<T: Send>(future: T) -> T {
                future
            }
            let result = require_send(request).await;
            match expected {
                Some(outcome) => assert_eq!(result.unwrap(), outcome),
                None => assert!(
                    matches!(result, Err(SandboxStoreError::Unavailable(detail)) if detail == "tail unavailable")
                ),
            }
            assert_eq!(*recorder.calls.lock().unwrap(), calls);
        }
    }
}

#[test]
fn stop_delete_admission_requires_exact_executing_slot() {
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::agent_worker::scoped_control_rules::{
        scoped_stop_delete_admission, ScopedStopDeleteAdmission::*,
    };

    for (kind, allowed) in [
        (MajorOpKind::StopAgent, TrackStop),
        (MajorOpKind::DeleteAgent, Delete),
        (MajorOpKind::RestartAgent, Refuse),
    ] {
        assert_eq!(
            scoped_stop_delete_admission(
                kind,
                OpExecPhase::Executing,
                "agent",
                7,
                Some(("agent", 7)),
            ),
            allowed
        );
        for slot in [
            None,
            Some(("other", 7)),
            Some(("agent", 6)),
            Some(("agent", 8)),
        ] {
            assert_eq!(
                scoped_stop_delete_admission(kind, OpExecPhase::Executing, "agent", 7, slot),
                Refuse
            );
        }
        assert_eq!(
            scoped_stop_delete_admission(
                kind,
                OpExecPhase::FencingRollback,
                "agent",
                7,
                Some(("agent", 7)),
            ),
            Refuse
        );
    }
}

#[test]
fn stop_delete_budget_switches_to_confirmed_custody() {
    use cma_sandbox_ops::agent_worker::scoped_control_rules::scoped_stop_delete_budget;

    assert_eq!(scoped_stop_delete_budget(true, 9, 10, 20), Some(1));
    assert_eq!(scoped_stop_delete_budget(true, 10, 10, 20), Some(10));
    assert_eq!(scoped_stop_delete_budget(false, 9, 10, 20), Some(11));
    assert_eq!(scoped_stop_delete_budget(true, 20, 10, 20), None);
    assert_eq!(scoped_stop_delete_budget(false, 21, 10, 20), None);
    assert_eq!(
        scoped_stop_delete_budget(false, i64::MIN, 0, i64::MAX),
        Some(i64::MAX as u64)
    );
}

#[tokio::test]
async fn stop_delete_dispatch_preserves_original_request_and_effect_order() {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use cma_operation_runner::fenced_timeout::{
        ExecError, OperationContext, OperationResource, Outcome, QuiescenceTarget, RollbackCause,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::agent_worker::{
        agent_control_dispatch::{
            dispatch_agent_control, AgentControlClaim, AgentControlDispatchPort,
        },
        scoped_stop_delete::{
            dispatch_scoped_stop_delete, ScopedStopDeletePort, ScopedStopDeleteTarget,
        },
        support::AgentContext,
    };
    use layer2_core::{
        agent_ownership::TrackedLifecycleLease,
        sandbox::{
            store::SandboxStoreError, Agent, AgentStatus, SandboxStatus, WorkspaceStatus, Worktree,
            WorktreeStatus,
        },
        AgentId,
    };
    use layer3_adapter::{
        wire::v4::{PurgeAgentSlotRequest, StopAgentRequest, WorktreeTarget},
        RuntimeHandle,
    };

    struct Recorder {
        context: AgentContext,
        calls: Mutex<Vec<&'static str>>,
        clock: i64,
        expiry: i64,
        tracking_fails: bool,
        observed: Option<Agent>,
    }

    impl ScopedStopDeletePort for Recorder {
        fn track(
            &self,
            _: &Agent,
            _: &ActiveOpLease,
        ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()> {
            self.calls.lock().unwrap().push("track");
            if self.tracking_fails {
                Err(())
            } else {
                Ok(None)
            }
        }

        async fn context(
            &self,
            agent: &Agent,
            _: &ActiveOpLease,
        ) -> Result<AgentContext, SandboxStoreError> {
            assert_eq!(agent.id.as_str(), "agent-original");
            self.calls.lock().unwrap().push("context");
            Ok(AgentContext {
                sandbox: self.context.sandbox.clone(),
                workspace: self.context.workspace.clone(),
                worktree: self.context.worktree.clone(),
                runtime: self.context.runtime.clone(),
                runtime_status: None,
            })
        }

        fn clock_ms(&self) -> Option<i64> {
            self.calls.lock().unwrap().push("clock");
            Some(self.clock)
        }

        fn confirm(
            &self,
            tracked: Option<&TrackedLifecycleLease>,
            lease: &ActiveOpLease,
        ) -> Result<ActiveOpLease, SandboxStoreError> {
            assert!(tracked.is_none());
            self.calls.lock().unwrap().push("confirm");
            let mut lease = lease.clone();
            lease.lease_until_ms = self.expiry;
            Ok(lease)
        }

        fn fence(&self, agent: &AgentId, generation: Option<u64>, fence: u64) {
            assert_eq!(agent.as_str(), "agent-original");
            assert_eq!(generation, Some(17));
            assert_eq!(fence, 1);
            self.calls.lock().unwrap().push("fence");
        }

        async fn stop(
            &self,
            target: &ScopedStopDeleteTarget<'_>,
            context: &AgentContext,
            tracked: Option<&TrackedLifecycleLease>,
            request: StopAgentRequest,
            timeout: Duration,
        ) -> Result<Outcome, ExecError<SandboxStoreError>> {
            assert!(tracked.is_none());
            assert_eq!(context.runtime, self.context.runtime);
            assert_eq!(request.authority_fence, 1);
            assert_eq!(request.request.slot.as_str(), "agent-original");
            assert_eq!(
                request.request.rt_op_id,
                target
                    .operation
                    .lease
                    .effect_keys("agent-original")
                    .supervisor_operation_key("stop_agent")
                    .to_string()
            );
            let provenance = request.provenance.unwrap();
            assert_eq!(provenance.originating_fence, 1);
            assert_eq!(provenance.runtime.home_identity, target.home_identity);
            assert_eq!(provenance.runtime.generation, 1);
            assert_eq!(
                provenance.runtime.sandbox_id,
                target.agent.sandbox_id.as_str()
            );
            assert_eq!(
                provenance.workspace_id.as_deref(),
                Some(target.agent.workspace_id.as_str())
            );
            assert_eq!(timeout, Duration::from_millis(10));
            self.calls.lock().unwrap().push("stop");
            Ok(Outcome::Published)
        }

        async fn delete(
            &self,
            target: &ScopedStopDeleteTarget<'_>,
            context: &AgentContext,
            request: PurgeAgentSlotRequest,
            timeout: Duration,
        ) -> Result<Outcome, ExecError<SandboxStoreError>> {
            assert_eq!(context.runtime, self.context.runtime);
            assert_eq!(request.authority_fence, 1);
            assert_eq!(request.request.slot.as_str(), "agent-original");
            assert_eq!(request.request.worktree.as_ref(), Some(target.worktree));
            assert_eq!(
                request.request.rt_op_id,
                target
                    .operation
                    .lease
                    .effect_keys("agent-original")
                    .supervisor_operation_key("purge_agent_slot")
                    .to_string()
            );
            let provenance = request.provenance.unwrap();
            assert_eq!(provenance.originating_fence, 1);
            assert_eq!(provenance.runtime.home_identity, target.home_identity);
            assert_eq!(provenance.runtime.generation, 1);
            assert_eq!(timeout, Duration::from_millis(10));
            self.calls.lock().unwrap().push("delete");
            Ok(Outcome::Published)
        }
    }

    impl AgentControlDispatchPort for Recorder {
        async fn read_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
            assert_eq!(id.as_str(), "agent-original");
            self.calls.lock().unwrap().push("read agent");
            Ok(self.observed.clone())
        }

        async fn restart_rollback(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
        ) -> Result<Outcome, SandboxStoreError> {
            assert_eq!(agent.id.as_str(), "agent-original");
            assert_eq!(lease.phase, OpExecPhase::FencingRollback);
            self.calls.lock().unwrap().push("existing rollback");
            Ok(Outcome::RolledBack)
        }

        async fn reserve_restart_rollback(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
            cause: RollbackCause,
        ) -> Result<Outcome, SandboxStoreError> {
            assert_eq!(agent.id.as_str(), "agent-original");
            assert_eq!(lease.deadline_at_ms, 4_100);
            assert_eq!(cause, RollbackCause::Deadline);
            self.calls.lock().unwrap().push("reserve rollback");
            Ok(Outcome::RolledBack)
        }

        async fn restart(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
        ) -> Result<Outcome, SandboxStoreError> {
            assert_eq!(agent.id.as_str(), "agent-original");
            assert_eq!(lease.phase, OpExecPhase::Executing);
            self.calls.lock().unwrap().push("restart");
            Ok(Outcome::Published)
        }
    }

    let (sandbox, process) = super::runtime_authority_fixture();
    let mut agent = super::retained_agent_fixture::agent_fixture();
    agent.sandbox_id = sandbox.id.clone();
    agent.conversation.runtime_generation = Some(17);
    let mut workspace = super::worker_custody::workspace_fixture(&sandbox);
    workspace.status = WorkspaceStatus::Ready;
    agent.workspace_id = workspace.id.clone();
    let worktree = Worktree {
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
        revision: 1,
    };
    let original = WorktreeTarget {
        workspace: workspace.name.clone(),
        name: worktree.name.clone(),
    };
    let runtime = RuntimeHandle::new(sandbox.runtime.as_ref().unwrap().runtime_id.as_str());

    for (fault, kind, expected, calls) in [
        (
            "stop",
            MajorOpKind::StopAgent,
            Some(Outcome::Published),
            &["track", "context", "clock", "confirm", "fence", "stop"][..],
        ),
        (
            "delete",
            MajorOpKind::DeleteAgent,
            Some(Outcome::Published),
            &["context", "clock", "confirm", "fence", "delete"][..],
        ),
        ("invalid slot", MajorOpKind::DeleteAgent, None, &[][..]),
        (
            "tracking failure",
            MajorOpKind::StopAgent,
            Some(Outcome::StaleFence),
            &["track"][..],
        ),
        (
            "foreign home",
            MajorOpKind::DeleteAgent,
            Some(Outcome::Superseded),
            &["context"][..],
        ),
        (
            "provider not ready",
            MajorOpKind::DeleteAgent,
            Some(Outcome::AwaitingQuiescence),
            &["context"][..],
        ),
        (
            "expired",
            MajorOpKind::DeleteAgent,
            Some(Outcome::AwaitingQuiescence),
            &["context", "clock", "confirm"][..],
        ),
    ] {
        let mut lease =
            ActiveOpLease::successor(None, "control".into(), kind, "member".into(), 1).unwrap();
        lease.deadline_at_ms = 100;
        let operation = OperationContext {
            sandbox_id: sandbox.id.clone(),
            resource: OperationResource::Agent(agent.id.to_string()),
            lease,
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: runtime.as_str().to_owned(),
                boot_id: process.boot_id.clone(),
                slot: if fault == "invalid slot" {
                    "other".into()
                } else {
                    agent.id.to_string()
                },
                authority_fence: 1,
            },
        };
        let mut observed_sandbox = sandbox.clone();
        if fault == "provider not ready" {
            observed_sandbox.status = SandboxStatus::Provisioning;
        }
        let port = Recorder {
            context: AgentContext {
                sandbox: observed_sandbox,
                workspace: workspace.clone(),
                worktree: worktree.clone(),
                runtime: runtime.clone(),
                runtime_status: None,
            },
            calls: Mutex::new(vec![]),
            clock: 100,
            expiry: if fault == "expired" { 100 } else { 110 },
            tracking_fails: fault == "tracking failure",
            observed: None,
        };
        let pending = dispatch_scoped_stop_delete(
            &port,
            ScopedStopDeleteTarget {
                operation: &operation,
                agent: &agent,
                worktree: &original,
                home_identity: if fault == "foreign home" {
                    "foreign-home"
                } else {
                    &process.home_identity
                },
            },
        );
        fn require_send<T: Send>(future: T) -> T {
            future
        }
        let result = require_send(pending).await;
        match expected {
            Some(outcome) => assert_eq!(result.unwrap(), outcome, "{fault}"),
            None => assert!(matches!(result, Err(ExecError::MismatchedProof)), "{fault}"),
        }
        assert_eq!(*port.calls.lock().unwrap(), calls, "{fault}");
    }

    let mut restarting = agent.clone();
    restarting.status = AgentStatus::Restarting;
    let mut foreign = restarting.clone();
    foreign.owner = layer2_core::SubjectId("displaced-owner".into());
    let mut lease = ActiveOpLease::successor(
        None,
        "restart".into(),
        MajorOpKind::RestartAgent,
        "member".into(),
        1,
    )
    .unwrap();
    lease.deadline_at_ms = 4_100;
    let mut operation = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Agent(agent.id.to_string()),
        lease,
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: runtime.as_str().to_owned(),
            boot_id: process.boot_id.clone(),
            slot: agent.id.to_string(),
            authority_fence: 1,
        },
    };
    for (kind, observed, phase, clock, expected, calls) in [
        (
            "missing",
            None,
            OpExecPhase::Executing,
            100,
            Outcome::Superseded,
            &["read agent"][..],
        ),
        (
            "foreign",
            Some(foreign),
            OpExecPhase::Executing,
            100,
            Outcome::Superseded,
            &["read agent"][..],
        ),
        (
            "fencing",
            Some(restarting.clone()),
            OpExecPhase::FencingRollback,
            100,
            Outcome::RolledBack,
            &["read agent", "existing rollback"][..],
        ),
        (
            "before cutoff",
            Some(restarting.clone()),
            OpExecPhase::Executing,
            99,
            Outcome::Published,
            &["read agent", "clock", "restart"][..],
        ),
        (
            "at cutoff",
            Some(restarting.clone()),
            OpExecPhase::Executing,
            100,
            Outcome::RolledBack,
            &["read agent", "clock", "reserve rollback"][..],
        ),
    ] {
        operation.lease.phase = phase;
        let port = Recorder {
            context: AgentContext {
                sandbox: sandbox.clone(),
                workspace: workspace.clone(),
                worktree: worktree.clone(),
                runtime: runtime.clone(),
                runtime_status: None,
            },
            calls: Mutex::new(vec![]),
            clock,
            expiry: 110,
            tracking_fails: false,
            observed,
        };
        let outcome = dispatch_agent_control(
            &port,
            AgentControlClaim {
                operation: &operation,
                status: AgentStatus::Restarting,
                owner: &restarting.owner,
                workspace: &restarting.workspace_id,
                worktree_id: &restarting.worktree_id,
                worktree: &original,
                home_identity: &process.home_identity,
            },
        )
        .await
        .unwrap();
        assert_eq!(outcome, expected, "{kind}");
        assert_eq!(*port.calls.lock().unwrap(), calls, "{kind}");
    }
}

#[tokio::test]
async fn control_store_claim_preserves_original_fields_and_lazy_read() {
    use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::agent_worker::control_claim::claim_agent_control;
    use layer2_core::sandbox::{store::SandboxStoreError, AgentStatus, Worktree, WorktreeStatus};

    let waiting = claim_agent_control(Some(17), async {
        panic!("workspace wait must skip the Agent control claim");
    })
    .await
    .unwrap();
    assert!(waiting.is_none());
    assert!(claim_agent_control(None, async { Ok(None) })
        .await
        .unwrap()
        .is_none());

    let (sandbox, runtime) = super::runtime_authority_fixture();
    let mut agent = super::retained_agent_fixture::agent_fixture();
    agent.sandbox_id = sandbox.id.clone();
    agent.work.attempts = 3;
    let workspace = super::worker_custody::workspace_fixture(&sandbox);
    let tree = Worktree {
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
        revision: 1,
    };
    let lease = ActiveOpLease::successor(
        None,
        "control".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        1,
    )
    .unwrap();
    let inputs = |sandbox| {
        (
            agent.clone(),
            sandbox,
            workspace.clone(),
            tree.clone(),
            lease.clone(),
            AgentStatus::Stopping,
            9,
        )
    };
    let claimed = claim_agent_control(None, async { Ok(Some(inputs(sandbox.clone()))) })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.context.sandbox_id, sandbox.id);
    assert_eq!(
        claimed.context.resource,
        OperationResource::Agent(agent.id.to_string())
    );
    assert_eq!(claimed.context.owner_epoch, 9);
    assert_eq!(claimed.context.runtime_generation, runtime.generation);
    assert_eq!(claimed.context.attempt, 3);
    assert_eq!(claimed.context.lease, lease);
    assert_eq!(
        claimed.context.quiescence_target,
        QuiescenceTarget::AgentSlot {
            runtime_id: sandbox.runtime.as_ref().unwrap().runtime_id.clone(),
            boot_id: runtime.boot_id,
            slot: agent.id.to_string(),
            authority_fence: lease.op_fence,
        }
    );
    assert_eq!(claimed.status, AgentStatus::Stopping);
    assert_eq!(claimed.owner, agent.owner);
    assert_eq!(claimed.workspace_id, workspace.id);
    assert_eq!(claimed.worktree_id, tree.id);
    assert_eq!(claimed.worktree.workspace, workspace.name);
    assert_eq!(claimed.worktree.name, tree.name);
    assert_eq!(claimed.home_identity, runtime.home_identity);

    let mut invalid_runtime = sandbox.clone();
    invalid_runtime
        .runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(0);
    let mut missing_home = sandbox;
    missing_home.lifecycle.home = None;
    for bad in [invalid_runtime, missing_home] {
        let result = claim_agent_control(None, async { Ok(Some(inputs(bad))) }).await;
        assert!(matches!(
            result,
            Err(SandboxStoreError::InvalidTransaction(
                "Agent control claim lacks a retained runtime"
            ))
        ));
    }
}

#[tokio::test]
async fn control_store_confirmation_reads_only_the_original_owner() {
    use std::cell::Cell;

    use cma_operation_runner::fenced_timeout::{
        Confirmed, OperationContext, OperationResource, QuiescenceTarget,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::agent_worker::control_claim::confirm_agent_control;
    use layer2_core::{agent_ownership::OwnershipToken, AgentId, SandboxId};

    let owner = OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        epoch: 7,
        protocol: 1,
    };
    let mut operation = OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Agent("agent".into()),
        lease: ActiveOpLease::successor(
            None,
            "control".into(),
            MajorOpKind::DeleteAgent,
            "member".into(),
            1,
        )
        .unwrap(),
        owner_epoch: 7,
        runtime_generation: 3,
        attempt: 0,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            slot: "agent".into(),
            authority_fence: 1,
        },
    };
    let count = &Cell::new(0);
    let owner_id = &owner.agent_id;
    let result = confirm_agent_control(
        &operation,
        || {
            assert_eq!(count.replace(1), 0);
            Some(owner.clone())
        },
        |id| async move {
            assert_eq!(count.replace(2), 1);
            assert_eq!(&id, owner_id);
            Ok(true)
        },
    )
    .await
    .unwrap();
    assert_eq!(result, Confirmed::Applied(()));
    assert_eq!(count.get(), 2);

    for observed in [
        None,
        Some(OwnershipToken {
            agent_id: AgentId("other".into()),
            ..owner.clone()
        }),
        Some(OwnershipToken {
            instance_id: "other".into(),
            ..owner.clone()
        }),
        Some(OwnershipToken {
            epoch: 8,
            ..owner.clone()
        }),
    ] {
        let outcome = confirm_agent_control(
            &operation,
            || observed,
            |_| async { panic!("wrong owner read custody") },
        )
        .await
        .unwrap();
        assert_eq!(outcome, Confirmed::StaleFence);
    }

    let outcome = confirm_agent_control(&operation, || Some(owner), |_| async { Ok(false) })
        .await
        .unwrap();
    assert_eq!(outcome, Confirmed::Superseded);
    operation.resource = OperationResource::Sandbox;
    let outcome = confirm_agent_control(
        &operation,
        || panic!("foreign resource read task-local Agent owner"),
        |_| async { panic!("foreign resource read custody") },
    )
    .await
    .unwrap();
    assert_eq!(outcome, Confirmed::Superseded);
}
