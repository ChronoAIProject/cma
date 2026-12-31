use std::sync::Mutex;

use cma_operation_runner::fenced_timeout::{
    pause::{suspend_retained, PauseObservation, RetainedPausePort},
    pause_rules::{pause_action, pause_generation, PauseAction},
    OperationResource,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus},
};

#[test]
fn rollback_restores_only_the_exact_still_parked_agent() {
    use cma_operation_runner::fenced_timeout::pause_rules::{
        pause_restore_step, ParkedAgent, ParkedAgentRecord, PauseRestoreStep,
    };

    for (id, parent, owner, fence, status, generation, turn, timeout, expected) in [
        (
            "agent",
            "parent",
            "owner",
            8,
            AgentStatus::Paused,
            Some(4),
            false,
            false,
            "restore",
        ),
        (
            "agent",
            "parent",
            "owner",
            8,
            AgentStatus::Ready,
            Some(4),
            false,
            false,
            "skip",
        ),
        (
            "agent",
            "parent",
            "owner",
            9,
            AgentStatus::Paused,
            Some(4),
            false,
            false,
            "skip",
        ),
        (
            "foreign",
            "parent",
            "owner",
            8,
            AgentStatus::Paused,
            Some(4),
            false,
            false,
            "refuse",
        ),
        (
            "agent",
            "foreign",
            "owner",
            8,
            AgentStatus::Paused,
            Some(4),
            false,
            false,
            "refuse",
        ),
        (
            "agent",
            "parent",
            "foreign",
            8,
            AgentStatus::Paused,
            Some(4),
            false,
            false,
            "refuse",
        ),
        (
            "agent",
            "parent",
            "owner",
            8,
            AgentStatus::Paused,
            Some(5),
            false,
            false,
            "refuse",
        ),
        (
            "agent",
            "parent",
            "owner",
            8,
            AgentStatus::Paused,
            Some(4),
            true,
            false,
            "refuse",
        ),
        (
            "agent",
            "parent",
            "owner",
            8,
            AgentStatus::Paused,
            Some(4),
            false,
            true,
            "refuse",
        ),
    ] {
        let record = ParkedAgentRecord {
            id: "agent",
            fence: 8,
            observed: Some(ParkedAgent {
                id,
                parent,
                owner,
                fence,
                status,
                generation,
                has_turn: turn,
                has_timeout: timeout,
                row: &47,
            }),
        };
        let outcome = pause_restore_step("parent", "owner", 4, &record);
        assert!(matches!(
            (expected, outcome),
            ("restore", PauseRestoreStep::Restore(&47))
                | ("skip", PauseRestoreStep::Skip)
                | ("refuse", PauseRestoreStep::Refuse)
        ));
    }
}

#[test]
fn rollback_plan_preserves_all_recorded_positions() {
    use cma_operation_runner::fenced_timeout::pause_rules::{
        pause_restore_plan, ParkedAgent, ParkedAgentRecord, PauseRestoreStep,
    };

    let rows = [
        ParkedAgentRecord {
            id: "first",
            fence: 1,
            observed: Some(ParkedAgent {
                id: "first",
                parent: "parent",
                owner: "owner",
                fence: 1,
                status: AgentStatus::Paused,
                generation: Some(4),
                has_turn: false,
                has_timeout: false,
                row: &41,
            }),
        },
        ParkedAgentRecord {
            id: "missing",
            fence: 2,
            observed: None,
        },
        ParkedAgentRecord {
            id: "last",
            fence: 3,
            observed: Some(ParkedAgent {
                id: "last",
                parent: "parent",
                owner: "owner",
                fence: 3,
                status: AgentStatus::Paused,
                generation: Some(4),
                has_turn: false,
                has_timeout: true,
                row: &43,
            }),
        },
    ];
    assert!(matches!(
        pause_restore_plan("parent", "owner", 4, &rows).as_slice(),
        [
            PauseRestoreStep::Restore(&41),
            PauseRestoreStep::Skip,
            PauseRestoreStep::Refuse
        ]
    ));
    assert!(pause_restore_plan::<u64>("parent", "owner", 4, &[]).is_empty());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Prepare,
    ReadRoster,
    Fence(usize),
    Placement,
    Suspend,
    Verify,
    Funding,
}

struct Recorder {
    observed_id: &'static str,
    phase: OpExecPhase,
    fail_at: Option<Effect>,
    calls: Mutex<Vec<Effect>>,
    permit: Mutex<Option<&'static str>>,
}

impl Recorder {
    fn record(&self, effect: Effect) -> Result<(), Effect> {
        self.calls.lock().unwrap().push(effect);
        if self.fail_at == Some(effect) {
            return Err(effect);
        }
        Ok(())
    }
}

impl RetainedPausePort for Recorder {
    type Prepared = (&'static str, [AgentStatus; 4]);
    type Finality = &'static str;
    type Error = Effect;

    fn observations(&self) -> PauseObservation<'_> {
        PauseObservation {
            resource: &OperationResource::Sandbox,
            claimed_id: "sbx_pause",
            observed_id: self.observed_id,
            kind: MajorOpKind::PauseSandbox,
            phase: self.phase,
            status: SandboxStatus::Pausing,
        }
    }

    async fn prepare(&self) -> Result<Self::Prepared, Self::Error> {
        self.record(Effect::Prepare)?;
        let permit = *self
            .permit
            .lock()
            .unwrap()
            .get_or_insert("original Suspend permit");
        self.record(Effect::ReadRoster)?;
        Ok((
            permit,
            [
                AgentStatus::Starting,
                AgentStatus::Paused,
                AgentStatus::Stopped,
                AgentStatus::Paused,
            ],
        ))
    }

    fn refused(&self) -> Self::Error {
        Effect::Prepare
    }

    fn roster(&self, prepared: &Self::Prepared) -> Vec<AgentStatus> {
        assert_eq!(*self.permit.lock().unwrap(), Some(prepared.0));
        prepared.1.to_vec()
    }

    fn fence_receiver(&self, prepared: &Self::Prepared, index: usize) {
        assert_eq!(*self.permit.lock().unwrap(), Some(prepared.0));
        self.record(Effect::Fence(index)).unwrap();
    }

    fn check_placement(&self, prepared: &Self::Prepared) -> Result<(), Self::Error> {
        assert_eq!(*self.permit.lock().unwrap(), Some(prepared.0));
        self.record(Effect::Placement)
    }

    async fn suspend(&self, prepared: &Self::Prepared) -> Result<(), Self::Error> {
        assert_eq!(*self.permit.lock().unwrap(), Some(prepared.0));
        assert_eq!(self.calls.lock().unwrap().last(), Some(&Effect::Placement));
        tokio::task::yield_now().await;
        self.record(Effect::Suspend)
    }

    async fn verify_suspended(
        &self,
        prepared: &Self::Prepared,
    ) -> Result<Self::Finality, Self::Error> {
        assert_eq!(*self.permit.lock().unwrap(), Some(prepared.0));
        assert_eq!(self.calls.lock().unwrap().last(), Some(&Effect::Suspend));
        tokio::task::yield_now().await;
        self.record(Effect::Verify)?;
        Ok("original retained runtime")
    }

    async fn settle_funding(&self) -> Result<(), Self::Error> {
        assert_eq!(self.calls.lock().unwrap().last(), Some(&Effect::Verify));
        tokio::task::yield_now().await;
        self.record(Effect::Funding)
    }
}

#[test]
fn pause_requires_the_actual_claim() {
    assert!(pause_generation(Some(7), 7));
    assert!(!pause_generation(Some(6), 7));
    assert!(!pause_generation(None, 7));
    for (resource, sandbox, kind, phase, status, expected) in [
        (
            OperationResource::Sandbox,
            "sbx_pause",
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            SandboxStatus::Pausing,
            PauseAction::Suspend,
        ),
        (
            OperationResource::Sandbox,
            "sbx_pause",
            MajorOpKind::PauseSandbox,
            OpExecPhase::FencingRollback,
            SandboxStatus::Pausing,
            PauseAction::ConfirmCancellation,
        ),
        (
            OperationResource::Agent("agt_other".into()),
            "sbx_pause",
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            SandboxStatus::Pausing,
            PauseAction::Refuse,
        ),
        (
            OperationResource::Sandbox,
            "sbx_other",
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            SandboxStatus::Pausing,
            PauseAction::Refuse,
        ),
        (
            OperationResource::Sandbox,
            "sbx_pause",
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing,
            SandboxStatus::Pausing,
            PauseAction::Refuse,
        ),
        (
            OperationResource::Sandbox,
            "sbx_pause",
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            SandboxStatus::Active,
            PauseAction::Refuse,
        ),
    ] {
        assert_eq!(
            pause_action(&resource, "sbx_pause", sandbox, kind, phase, status),
            expected
        );
    }
}

#[tokio::test]
async fn pause_orders_permit_fences_suspend_and_verification() {
    use Effect::*;
    let order = [
        Prepare,
        ReadRoster,
        Fence(1),
        Fence(3),
        Placement,
        Suspend,
        Verify,
        Funding,
    ];
    for failure in [
        None,
        Some(Prepare),
        Some(Placement),
        Some(Suspend),
        Some(Verify),
        Some(Funding),
    ] {
        let port = Recorder {
            observed_id: "sbx_pause",
            phase: OpExecPhase::Executing,
            fail_at: failure,
            calls: Mutex::new(Vec::new()),
            permit: Mutex::new(None),
        };
        let result = suspend_retained(&port).await;
        let calls = port.calls.into_inner().unwrap();
        if let Some(failure) = failure {
            assert_eq!(result, Err(failure));
            let last = order.iter().position(|effect| *effect == failure).unwrap();
            assert_eq!(calls, order[..=last]);
        } else {
            assert_eq!(result, Ok("original retained runtime"));
            assert_eq!(calls, order);
        }
    }

    for (observed_id, phase) in [
        ("sbx_pause", OpExecPhase::FencingRollback),
        ("sbx_other", OpExecPhase::Executing),
    ] {
        let refused = Recorder {
            observed_id,
            phase,
            fail_at: None,
            calls: Mutex::new(Vec::new()),
            permit: Mutex::new(None),
        };
        assert_eq!(suspend_retained(&refused).await, Err(Prepare));
        assert!(refused.calls.into_inner().unwrap().is_empty());
        assert_eq!(refused.permit.into_inner().unwrap(), None);
    }
}

#[tokio::test]
async fn pause_reuses_the_committed_permit_after_a_roster_read_failure() {
    use Effect::*;
    let predecessor = Recorder {
        observed_id: "sbx_pause",
        phase: OpExecPhase::Executing,
        fail_at: Some(ReadRoster),
        calls: Mutex::new(Vec::new()),
        permit: Mutex::new(None),
    };
    assert_eq!(suspend_retained(&predecessor).await, Err(ReadRoster));
    assert_eq!(*predecessor.calls.lock().unwrap(), [Prepare, ReadRoster],);
    let permit = predecessor.permit.into_inner().unwrap();
    assert_eq!(permit, Some("original Suspend permit"));

    let replacement = Recorder {
        observed_id: "sbx_pause",
        phase: OpExecPhase::Executing,
        fail_at: None,
        calls: Mutex::new(Vec::new()),
        permit: Mutex::new(permit),
    };
    assert_eq!(
        suspend_retained(&replacement).await,
        Ok("original retained runtime")
    );
    assert_eq!(*replacement.permit.lock().unwrap(), permit);
    assert_eq!(
        *replacement.calls.lock().unwrap(),
        [
            Prepare,
            ReadRoster,
            Fence(1),
            Fence(3),
            Placement,
            Suspend,
            Verify,
            Funding
        ],
    );
}

#[derive(Debug, thiserror::Error)]
#[error("retained runtime is unverified")]
struct TestStoreError;

impl cma_operation_runner::fenced_timeout::TimeoutError for TestStoreError {
    fn retained_runtime_unverified() -> Self {
        Self
    }
}

#[derive(Default)]
struct RollbackTrace {
    calls: Mutex<Vec<&'static str>>,
    persisted: Mutex<Option<cma_operation_runner::fenced_timeout::OperationContext>>,
}

impl RollbackTrace {
    fn record(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

#[async_trait::async_trait]
impl cma_operation_runner::fenced_timeout::TimeoutPersistence for RollbackTrace {
    type Error = TestStoreError;

    async fn refresh_incarnation(
        &self,
        context: &cma_operation_runner::fenced_timeout::OperationContext,
    ) -> Result<Option<cma_operation_runner::fenced_timeout::OperationContext>, Self::Error> {
        self.record("read current custody");
        Ok(Some(context.clone()))
    }

    async fn mark_fencing_rollback(
        &self,
        context: &cma_operation_runner::fenced_timeout::OperationContext,
        cause: Option<cma_operation_runner::fenced_timeout::RollbackCause>,
    ) -> Result<
        cma_operation_runner::fenced_timeout::Confirmed<
            cma_operation_runner::fenced_timeout::RollbackCause,
        >,
        Self::Error,
    > {
        use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
        let mut persisted = self.persisted.lock().unwrap();
        if let Some(cause) = cause {
            assert_eq!(cause, RollbackCause::Deadline);
            self.record("commit rollback phase");
            let mut rollback = context.clone();
            rollback.lease.phase = OpExecPhase::FencingRollback;
            *persisted = Some(rollback);
            Ok(Confirmed::Applied(cause))
        } else {
            self.record("confirm persisted rollback phase");
            assert_eq!(persisted.as_ref(), Some(context));
            Ok(Confirmed::Replayed(RollbackCause::Deadline))
        }
    }

    async fn schedule_retry(
        &self,
        _: &cma_operation_runner::fenced_timeout::OperationContext,
        _: i64,
    ) -> Result<cma_operation_runner::fenced_timeout::Confirmed<()>, Self::Error> {
        unreachable!("expired Pause cannot schedule forward work")
    }
}

fn pause_context() -> cma_operation_runner::fenced_timeout::OperationContext {
    use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceTarget};
    use cma_sandbox_domain::lease::ActiveOpLease;
    use cma_types::SandboxId;

    OperationContext {
        sandbox_id: SandboxId("sbx_pause".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "pause-before-replacement".into(),
            MajorOpKind::PauseSandbox,
            "member".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 7,
        attempt: 1,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
    }
}

#[tokio::test]
async fn a_scoped_pause_confirms_rollback_only_on_the_next_qualified_sweep() {
    use cma_operation_runner::fenced_timeout::{
        pause_rules::rollback_receiver_scope, Confirmed, FencedTimeoutGuard, Outcome,
        QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, RollbackCause,
    };
    let port = RollbackTrace::default();
    let context = pause_context();
    let wall_clock = || context.lease.deadline_at_ms;
    let first = FencedTimeoutGuard::new(&port, &wall_clock);
    let outcome = first
        .run(
            &context,
            async { panic!("an expired attempt cannot suspend") },
            async |rollback| {
                assert!(!rollback_receiver_scope(
                    true,
                    context.lease.phase,
                    rollback.lease.phase
                ));
                port.record("defer for a newly qualified scope");
                Ok(None)
            },
            async |(): ()| panic!("an expired attempt cannot publish Paused"),
            async |_: QuiescenceProof, _| panic!("the executing scope cannot publish Active"),
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::AwaitingQuiescence);
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "read current custody",
            "commit rollback phase",
            "defer for a newly qualified scope"
        ],
    );

    let rollback = port.persisted.lock().unwrap().clone().unwrap();
    port.record("qualify the reloaded rollback scope");
    let second = FencedTimeoutGuard::new(&port, &|| panic!("rollback has no forward budget"));
    let outcome = second
        .run(
            &rollback,
            async { panic!("rollback cannot suspend") },
            async |current| {
                assert!(rollback_receiver_scope(
                    true,
                    rollback.lease.phase,
                    current.lease.phase
                ));
                port.record("fence suspend dispatch");
                port.record("verify original ready runtime");
                Ok(QuiescenceProof::confirm(
                    current,
                    QuiescenceEvidence::RetainedRuntime {
                        authority: QuiescenceAuthority {
                            action_key: current.quiescence_key().to_string(),
                            runtime_generation: 7,
                            owner_member: "member".into(),
                            owner_epoch: 3,
                        },
                        runtime_id: "runtime".into(),
                        boot_id: "boot".into(),
                        home_identity: "home".into(),
                        suspend_dispatch_closed: true,
                        original_runtime_ready: true,
                    },
                ))
            },
            async |(): ()| panic!("rollback cannot publish Paused"),
            async |_: QuiescenceProof, cause| {
                assert_eq!(cause, RollbackCause::Deadline);
                port.record("publish Active");
                Ok(Confirmed::Applied(()))
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::RolledBack);
    assert_eq!(
        &port.calls.lock().unwrap()[3..],
        [
            "qualify the reloaded rollback scope",
            "read current custody",
            "confirm persisted rollback phase",
            "fence suspend dispatch",
            "verify original ready runtime",
            "read current custody",
            "publish Active",
        ],
    );
}

#[tokio::test]
async fn late_pause_success_cannot_publish_under_lost_custody() {
    use cma_operation_runner::fenced_timeout::{
        pause_rules::effect_with_current_custody, Confirmed, FencedTimeoutGuard, OperationContext,
        Outcome, QuiescenceProof,
    };

    let port = RollbackTrace::default();
    let context = pause_context();
    let guard = FencedTimeoutGuard::new(&port, &|| 1);
    let outcome = guard
        .run(
            &context,
            async {
                port.record("provider returns its original receipt");
                port.record("tracked custody no longer matches");
                effect_with_current_custody(Ok("original receipt"), false)
            },
            async |_: &OperationContext| panic!("displaced custody cannot start rollback"),
            async |_: &str| panic!("displaced custody cannot publish the receipt"),
            async |_: QuiescenceProof, _| -> Result<Confirmed<()>, TestStoreError> {
                panic!("displaced custody cannot publish rollback")
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Superseded);
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "provider returns its original receipt",
            "tracked custody no longer matches"
        ],
    );
}

#[test]
fn pause_cancellation_requires_a_serving_runtime() {
    use cma_operation_runner::fenced_timeout::pause_rules::pause_cancellation_runtime_ready;

    assert!(pause_cancellation_runtime_ready(true, true, false));
    assert!(!pause_cancellation_runtime_ready(false, true, false));
    assert!(!pause_cancellation_runtime_ready(true, false, false));
    assert!(!pause_cancellation_runtime_ready(true, true, true));
}

#[test]
fn only_pause_completion_needs_the_final_current_custody_check() {
    use cma_operation_runner::fenced_timeout::pause_rules::pause_publication_needs_current_custody;
    use SandboxStatus::{Active, Paused, Pausing, Retiring, Reviving};

    assert!(pause_publication_needs_current_custody(Pausing, Paused));
    assert!(!pause_publication_needs_current_custody(Pausing, Active));
    assert!(!pause_publication_needs_current_custody(Reviving, Paused));
    assert!(!pause_publication_needs_current_custody(Paused, Paused));
    assert!(!pause_publication_needs_current_custody(Pausing, Retiring));
}
