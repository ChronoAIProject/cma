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
        ready_at_ms: i64,
    ) -> Result<cma_operation_runner::fenced_timeout::Confirmed<()>, Self::Error> {
        assert_eq!(ready_at_ms, 1_001);
        self.record("commit retry");
        Ok(cma_operation_runner::fenced_timeout::Confirmed::Applied(()))
    }

    fn arm_retry_wake(&self, _: tokio::time::Instant, ready_at_ms: i64) {
        assert_eq!(ready_at_ms, 1_001);
        self.record("arm retry wake");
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

#[test]
fn pause_cancellation_requires_its_kind_cause_and_evidence() {
    use cma_operation_runner::fenced_timeout::{
        pause_cancellation_authorized, QuiescenceAuthority, QuiescenceEvidence, RollbackCause,
    };

    let mut context = pause_context();
    context.lease.phase = OpExecPhase::FencingRollback;
    let key = context.quiescence_key();
    let evidence = QuiescenceEvidence::RetainedRuntime {
        authority: QuiescenceAuthority {
            action_key: key.to_string(),
            runtime_generation: context.runtime_generation,
            owner_member: context.lease.owner_member.clone(),
            owner_epoch: context.owner_epoch,
        },
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
        suspend_dispatch_closed: true,
        original_runtime_ready: true,
    };
    for cause in [RollbackCause::Deadline, RollbackCause::EffectRefused] {
        assert!(pause_cancellation_authorized(&context, cause, key.as_str(), &evidence));
        assert!(!pause_cancellation_authorized(&context, cause, "other", &evidence));
    }
    assert!(!pause_cancellation_authorized(
        &context, RollbackCause::CreateCredentialExpiry, key.as_str(), &evidence,
    ));
    context.lease.op_kind = MajorOpKind::ReviveSandbox;
    assert!(!pause_cancellation_authorized(
        &context, RollbackCause::Deadline, key.as_str(), &evidence,
    ));
}

#[tokio::test]
async fn a_scoped_pause_confirms_rollback_only_on_the_next_qualified_sweep() {
    use cma_operation_runner::fenced_timeout::{
        pause::confirm_retained_cancellation, pause_rules::rollback_receiver_scope, Confirmed,
        FencedTimeoutGuard, Outcome, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        RollbackCause,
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
                port.record("read retained Suspend permit");
                let trace = &port;
                confirm_retained_cancellation(
                    Confirmed::Replayed(Some(13)),
                    |permit| async move {
                        assert_eq!(permit, 13);
                        trace.record("fence suspend dispatch");
                        Ok(true)
                    },
                    || async {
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
                )
                .await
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
            "read retained Suspend permit",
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

#[test]
fn pause_cancellation_snapshot_requires_original_home() {
    use cma_operation_runner::fenced_timeout::{
        pause_rules::{
            pause_cancellation_snapshot_matches, PauseCancellationRuntime,
            PauseCancellationSnapshot,
        },
        QuiescenceTarget,
    };

    let target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        home_identity: "home-a".into(),
    };
    let runtime = PauseCancellationRuntime {
        id: "runtime-a",
        boot: Some("boot-a"),
        generation: Some(7),
    };
    let observed = PauseCancellationSnapshot {
        sandbox: "sandbox-a",
        status: SandboxStatus::Pausing,
        runtime: Some(runtime),
        home: Some("home-a"),
    };
    let matches = |observed| {
        pause_cancellation_snapshot_matches("sandbox-a", 7, &target, &observed, Some(13))
    };
    assert!(matches(observed));
    assert!(!matches(PauseCancellationSnapshot {
        sandbox: "sandbox-b",
        ..observed
    }));
    assert!(!matches(PauseCancellationSnapshot {
        status: SandboxStatus::Active,
        ..observed
    }));
    assert!(!matches(PauseCancellationSnapshot {
        runtime: None,
        ..observed
    }));
    assert!(!matches(PauseCancellationSnapshot {
        home: None,
        ..observed
    }));
    assert!(!matches(PauseCancellationSnapshot {
        home: Some("home-b"),
        ..observed
    }));
    for changed in [
        PauseCancellationRuntime {
            id: "runtime-b",
            ..runtime
        },
        PauseCancellationRuntime {
            boot: None,
            ..runtime
        },
        PauseCancellationRuntime {
            boot: Some("boot-b"),
            ..runtime
        },
        PauseCancellationRuntime {
            generation: Some(8),
            ..runtime
        },
    ] {
        assert!(!matches(PauseCancellationSnapshot {
            runtime: Some(changed),
            ..observed
        }));
    }
    assert!(!pause_cancellation_snapshot_matches(
        "sandbox-a",
        7,
        &target,
        &observed,
        None
    ));
    let agent = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        slot: "agent-slot".into(),
        authority_fence: 1,
    };
    assert!(!pause_cancellation_snapshot_matches(
        "sandbox-a",
        7,
        &agent,
        &observed,
        Some(13)
    ));
}

#[test]
fn pause_publication_requires_the_complete_forward_receipt() {
    use cma_operation_runner::fenced_timeout::pause_rules::pause_publication_receipt;
    use cma_sandbox_domain::runtime_binding::RuntimeBinding;

    let receipt = RuntimeBinding {
        runtime_id: "runtime-a".into(),
        boot_id: Some("boot-a".into()),
        runtime_version: "image-a".into(),
        provision_generation: Some(8),
        bound_at: "first binding".into(),
    };
    let lease = 7;
    let publish = |binding, home, time, lease| {
        pause_publication_receipt(
            &receipt,
            "home-a",
            SandboxStatus::Pausing,
            binding,
            home,
            time,
            lease,
        )
    };
    assert!(std::ptr::eq(
        publish(Some(&receipt), Some("home-a"), Some(20), Some(&lease)).unwrap(),
        &lease,
    ));
    for altered in [
        RuntimeBinding {
            runtime_version: "image-b".into(),
            ..receipt.clone()
        },
        RuntimeBinding {
            bound_at: "later binding".into(),
            ..receipt.clone()
        },
        RuntimeBinding {
            boot_id: None,
            ..receipt.clone()
        },
        RuntimeBinding {
            provision_generation: Some(9),
            ..receipt.clone()
        },
    ] {
        assert!(pause_publication_receipt(
            &receipt,
            "home-a",
            SandboxStatus::Pausing,
            Some(&altered),
            Some("home-a"),
            Some(20),
            Some(&lease),
        )
        .is_none());
    }
    assert!(publish(None, Some("home-a"), Some(20), Some(&lease)).is_none());
    assert!(publish(Some(&receipt), Some("home-b"), Some(20), Some(&lease)).is_none());
    assert!(publish(Some(&receipt), Some("home-a"), None, Some(&lease)).is_none());
    assert!(publish(Some(&receipt), Some("home-a"), Some(20), None).is_none());
    assert!(pause_publication_receipt(
        &receipt,
        "home-a",
        SandboxStatus::Paused,
        Some(&receipt),
        Some("home-a"),
        Some(20),
        Some(&lease),
    )
    .is_none());
}

#[test]
fn pause_cancellation_uses_only_confirmed_dispatch() {
    use cma_operation_runner::fenced_timeout::{
        pause_rules::{pause_cancellation_permit, PauseCancellationPermit},
        Confirmed,
    };

    for (observation, expected) in [
        (
            Confirmed::Applied(Some(13)),
            PauseCancellationPermit::Fence(13),
        ),
        (
            Confirmed::Replayed(Some(27)),
            PauseCancellationPermit::Fence(27),
        ),
        (
            Confirmed::Applied(None),
            PauseCancellationPermit::NoDispatch,
        ),
        (
            Confirmed::Replayed(None),
            PauseCancellationPermit::NoDispatch,
        ),
        (Confirmed::StaleFence, PauseCancellationPermit::Refuse),
        (Confirmed::Superseded, PauseCancellationPermit::Refuse),
    ] {
        assert_eq!(pause_cancellation_permit(observation), expected);
    }
}

#[tokio::test]
async fn pause_cancellation_inspects_only_after_confirmed_dispatch_closure() {
    use cma_operation_runner::fenced_timeout::{pause::confirm_retained_cancellation, Confirmed};

    for (read, fence, inspected, output, order) in [
        (
            Confirmed::Applied(Some(13)),
            Ok(true),
            Ok(Some("ready runtime")),
            Ok(Some("ready runtime")),
            &[("fence", Some(13)), ("inspect", None)][..],
        ),
        (
            Confirmed::Replayed(Some(27)),
            Ok(true),
            Ok(None),
            Ok(None),
            &[("fence", Some(27)), ("inspect", None)][..],
        ),
        (
            Confirmed::Applied(None),
            Ok(true),
            Ok(Some("ready runtime")),
            Ok(Some("ready runtime")),
            &[("inspect", None)][..],
        ),
        (
            Confirmed::Replayed(None),
            Ok(true),
            Err("inspection failed"),
            Err("inspection failed"),
            &[("inspect", None)][..],
        ),
        (Confirmed::StaleFence, Ok(true), Ok(None), Ok(None), &[][..]),
        (Confirmed::Superseded, Ok(true), Ok(None), Ok(None), &[][..]),
        (
            Confirmed::Replayed(Some(27)),
            Ok(false),
            Ok(Some("inspection must not run")),
            Ok(None),
            &[("fence", Some(27))][..],
        ),
        (
            Confirmed::Replayed(Some(27)),
            Err("provider fence failed"),
            Ok(Some("inspection must not run")),
            Err("provider fence failed"),
            &[("fence", Some(27))][..],
        ),
    ] {
        let calls = Mutex::new(Vec::new());
        let recorded = &calls;
        assert_eq!(
            confirm_retained_cancellation(
                read,
                |permit| async move {
                    recorded.lock().unwrap().push(("fence", Some(permit)));
                    fence
                },
                || async {
                    recorded.lock().unwrap().push(("inspect", None));
                    inspected
                },
            )
            .await,
            output
        );
        assert_eq!(*calls.lock().unwrap(), order);
    }
}

#[tokio::test]
async fn pause_publication_waits_for_funding_and_remains_fenced_at_the_deadline() {
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::time::Duration;

    use cma_operation_runner::fenced_timeout::{
        pause_rules::effect_with_current_custody, Confirmed, FencedTimeoutGuard, Outcome,
        PhaseBError, QuiescenceProof,
    };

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
    let context = pause_context();
    assert_eq!(context.lease.deadline_at_ms, 30_000);
    for (funding_failure, result_at, current, commit, expected, writes) in [
        (
            false,
            1,
            true,
            Confirmed::Applied(()),
            Outcome::Published,
            &["publish Paused"][..],
        ),
        (
            false,
            1,
            true,
            Confirmed::StaleFence,
            Outcome::StaleFence,
            &["publish Paused"][..],
        ),
        (
            false,
            1,
            false,
            Confirmed::Applied(()),
            Outcome::Superseded,
            &[][..],
        ),
        (
            true,
            1,
            true,
            Confirmed::Applied(()),
            Outcome::RetryScheduled,
            &["read current custody", "commit retry", "arm retry wake"][..],
        ),
        (
            false,
            30_000,
            true,
            Confirmed::Applied(()),
            Outcome::AwaitingQuiescence,
            &[
                "read current custody",
                "commit rollback phase",
                "await physical finality",
            ][..],
        ),
    ] {
        let effects = Recorder {
            observed_id: "sbx_pause",
            phase: context.lease.phase,
            fail_at: funding_failure.then_some(Funding),
            calls: Mutex::new(Vec::new()),
            permit: Mutex::new(None),
        };
        let store = RollbackTrace::default();
        let clock = AtomicI64::new(1);
        let now_ms = || clock.load(Ordering::Relaxed);
        let driver = FencedTimeoutGuard::new(&store, &now_ms);
        let outcome = driver
            .run(
                &context,
                async {
                    let result = suspend_retained(&effects).await.map_err(|error| {
                        assert_eq!(error, Funding);
                        PhaseBError::RetryAfter(Duration::from_secs(1))
                    });
                    clock.store(result_at, Ordering::Relaxed);
                    effect_with_current_custody(result, current)
                },
                async |rollback| {
                    assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
                    store.record("await physical finality");
                    Ok(None::<QuiescenceProof>)
                },
                async |receipt| {
                    assert_eq!(receipt, "original retained runtime");
                    assert_eq!(*effects.calls.lock().unwrap(), order);
                    store.record("publish Paused");
                    Ok(commit)
                },
                async |_: QuiescenceProof, _| panic!("Pause had no rollback finality"),
            )
            .await
            .unwrap();
        assert_eq!(outcome, expected);
        assert_eq!(*effects.calls.lock().unwrap(), order);
        assert_eq!(*store.calls.lock().unwrap(), writes);
    }
}

#[test]
fn pause_snapshot_read_preserves_loaded_row_and_distinguishes_failure() {
    use cma_operation_runner::fenced_timeout::{pause_rules::pause_snapshot_read, PhaseBError};
    use std::time::Duration;

    let delay = Duration::from_secs(1);
    let original = String::from("retained Sandbox");
    let allocation = original.as_ptr();
    let observed = pause_snapshot_read::<_, &str, _, ()>(Ok(Some(original)), delay).unwrap();
    assert_eq!(observed, "retained Sandbox");
    assert_eq!(observed.as_ptr(), allocation);
    assert_eq!(
        pause_snapshot_read::<String, &str, _, ()>(Ok(None), delay),
        Err(PhaseBError::CustodyLost)
    );
    assert_eq!(
        pause_snapshot_read::<String, _, _, ()>(Err("read failed"), delay),
        Err(PhaseBError::RetryAfter(delay))
    );
}

#[test]
fn pause_suspend_source_returns_the_original_pair_and_first_refusal() {
    use cma_operation_runner::fenced_timeout::pause_rules::{
        pause_suspend_source, PauseSuspendSourceError,
    };
    use cma_sandbox_domain::runtime_binding::RuntimeBinding;

    let binding = RuntimeBinding {
        runtime_id: "runtime-a".into(),
        boot_id: Some("boot-a".into()),
        runtime_version: "image-a".into(),
        provision_generation: Some(8),
        bound_at: "first binding".into(),
    };
    let home = String::from("home-a");
    let (selected_binding, selected_home) =
        pause_suspend_source(Some(&binding), Some(&home)).unwrap();
    assert!(std::ptr::eq(selected_binding, &binding));
    assert!(std::ptr::eq(selected_home, &home));
    assert_eq!(
        pause_suspend_source(None, Some(&home)).unwrap_err(),
        PauseSuspendSourceError::MissingRuntime
    );
    assert_eq!(
        pause_suspend_source::<String>(None, None).unwrap_err(),
        PauseSuspendSourceError::MissingRuntime
    );
    assert_eq!(
        pause_suspend_source::<String>(Some(&binding), None).unwrap_err(),
        PauseSuspendSourceError::MissingHome
    );
}

#[test]
fn pause_cancellation_borrows_only_the_original_generation() {
    use cma_operation_runner::fenced_timeout::pause_rules::pause_cancellation_binding;
    use cma_sandbox_domain::runtime_binding::RuntimeBinding;

    let binding = RuntimeBinding {
        runtime_id: "runtime-a".into(),
        boot_id: Some("boot-a".into()),
        runtime_version: "image-a".into(),
        provision_generation: Some(8),
        bound_at: "first binding".into(),
    };
    let selected = pause_cancellation_binding(Some(&binding), 8).unwrap();
    assert!(std::ptr::eq(selected, &binding));
    assert!(pause_cancellation_binding(Some(&binding), 7).is_none());
    assert!(pause_cancellation_binding(Some(&binding), 9).is_none());
    assert!(pause_cancellation_binding(None, 8).is_none());

    let unnumbered = RuntimeBinding {
        provision_generation: None,
        ..binding
    };
    assert!(pause_cancellation_binding(Some(&unnumbered), 8).is_none());
}

#[test]
fn pause_suspend_checks_home_before_generation() {
    use cma_operation_runner::fenced_timeout::pause_rules::{
        pause_suspend_eligibility, PauseSuspendError,
    };

    assert!(pause_suspend_eligibility::<&str>(Ok(()), Some(8), 8).is_ok());
    for generation in [None, Some(7), Some(9)] {
        assert!(matches!(
            pause_suspend_eligibility::<&str>(Ok(()), generation, 8),
            Err(PauseSuspendError::CustodyLost)
        ));
    }
    for generation in [None, Some(7), Some(8)] {
        let rejected_home = String::from("Home attachment changed");
        let original = rejected_home.as_ptr();
        let Err(PauseSuspendError::Home(error)) =
            pause_suspend_eligibility(Err(rejected_home), generation, 8)
        else {
            panic!("the actual Home error must take precedence");
        };
        assert_eq!(error, "Home attachment changed");
        assert_eq!(error.as_ptr(), original);
    }
}
