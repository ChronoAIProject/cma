use cma_operation_runner::fenced_timeout::{
    driver_rules::*, native_retry_published, quiescence_evidence_matches, retry_wake_ms, Confirmed,
    ExecError, FencedTimeoutGuard, OperationContext, OperationResource, Outcome, PhaseBError,
    QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, QuiescenceTarget, RollbackCause,
    TimeoutError, TimeoutPersistence,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_types::operation_keys::DeterministicKeyTree;
use cma_types::SandboxId;
use std::time::Duration;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicI64, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::time::Instant;

fn operation() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "operation".into(),
            MajorOpKind::RemoveWorkspace,
            "owner".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 7,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        },
    }
}

fn evidence(context: &OperationContext) -> QuiescenceEvidence {
    QuiescenceEvidence::Allocation {
        authority: QuiescenceAuthority {
            action_key: context.quiescence_key().to_string(),
            runtime_generation: 7,
            owner_member: "owner".into(),
            owner_epoch: 3,
        },
        target: context.quiescence_target.clone(),
        late_requests_fenced: true,
        inventory_complete: true,
        surviving_pods: 0,
    }
}

#[test]
fn rollback_evidence_keeps_epoch_phase_and_physical_finality() {
    let mut context = operation();
    let observed = evidence(&context);
    assert!(QuiescenceProof::confirm(&context, observed.clone()).is_none());

    context.lease.phase = OpExecPhase::FencingRollback;
    assert!(QuiescenceProof::confirm(&context, observed.clone()).is_some());
    assert!(!quiescence_evidence_matches(
        &context,
        "different-key",
        &observed
    ));

    let QuiescenceEvidence::Allocation {
        mut authority,
        target,
        ..
    } = observed
    else {
        unreachable!()
    };
    authority.owner_epoch = 2;
    assert!(QuiescenceProof::confirm(
        &context,
        QuiescenceEvidence::Allocation {
            authority,
            target,
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        },
    )
    .is_none());
    assert!(!RollbackCause::CreateCredentialExpiry.applies_to(&context));
    assert!(RollbackCause::Deadline.applies_to(&context));
}

#[test]
fn rollback_proof_requires_the_original_context_key() {
    let mut context = operation();
    context.resource = OperationResource::Agent("agent".into());
    context.quiescence_target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "agent".into(),
        authority_fence: 7,
    };
    assert_eq!(quiescence_match_key(&context), None);
    let key = DeterministicKeyTree::new("agent", "operation", 1)
        .supervisor_operation_key("rollback.fence_agent_slot");
    let observed = QuiescenceEvidence::AgentSlot {
        authority: QuiescenceAuthority {
            action_key: key.to_string(),
            runtime_generation: 7,
            owner_member: "owner".into(),
            owner_epoch: 3,
        },
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "agent".into(),
        authority_fence: 8,
        surviving_processes: 0,
    };
    assert!(QuiescenceProof::confirm(&context, observed.clone()).is_none());
    context.lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        quiescence_match_key(&context),
        Some(QuiescenceKeyFields {
            resource: "agent",
            operation: "operation",
            originating_fence: 1,
            action: "rollback.fence_agent_slot",
        })
    );
    assert_eq!(context.quiescence_key(), key);
    assert!(quiescence_proof_matches(
        &context,
        Some(key.as_str()),
        &observed
    ));
    assert!(!quiescence_proof_matches(&context, None, &observed));
    let proof = QuiescenceProof::confirm(&context, observed.clone()).unwrap();
    let mut successor = context.clone();
    successor.lease = successor.lease.take_over("new".into(), 1).unwrap();
    successor.owner_epoch = 4;
    assert_eq!(successor.lease.op_fence, 2);
    assert_eq!(successor.quiescence_key(), key);
    assert!(!proof.matches(&successor));
    let QuiescenceEvidence::AgentSlot {
        mut authority,
        runtime_id,
        boot_id,
        slot,
        authority_fence,
        surviving_processes,
    } = observed
    else {
        unreachable!()
    };
    authority.owner_member = "new".into();
    authority.owner_epoch = 4;
    let confirmed = QuiescenceEvidence::AgentSlot {
        authority: authority.clone(),
        runtime_id: runtime_id.clone(),
        boot_id: boot_id.clone(),
        slot: slot.clone(),
        authority_fence,
        surviving_processes,
    };
    assert!(QuiescenceProof::confirm(&successor, confirmed.clone()).is_some());
    let wrong_key = DeterministicKeyTree::new("agent", "operation", 2)
        .supervisor_operation_key("rollback.fence_agent_slot");
    authority.action_key = wrong_key.to_string();
    assert!(QuiescenceProof::confirm(
        &successor,
        QuiescenceEvidence::AgentSlot {
            authority,
            runtime_id,
            boot_id,
            slot,
            authority_fence,
            surviving_processes,
        }
    )
    .is_none());
    let mut changed_context = successor.clone();
    changed_context.resource = OperationResource::Agent("other".into());
    assert!(QuiescenceProof::confirm(&changed_context, confirmed).is_none());
}

#[test]
fn timeout_entry_keeps_phase_and_deadline_precedence() {
    let kind = MajorOpKind::StartAgent;
    assert_eq!(
        timeout_entry(OpExecPhase::FencingRollback, kind, 5_000, Some(9_000)),
        TimeoutEntry::BeginRollback(None)
    );
    assert_eq!(
        timeout_entry(OpExecPhase::Executing, kind, 5_000, None),
        TimeoutEntry::ReadWall
    );
    assert_eq!(
        timeout_entry(OpExecPhase::Executing, kind, 5_000, Some(2_000)),
        TimeoutEntry::BeginRollback(Some(RollbackCause::Deadline))
    );
    assert_eq!(
        timeout_entry(OpExecPhase::Executing, kind, 5_000, Some(1_999)),
        TimeoutEntry::Poll {
            deadline_ms: 2_000,
            remaining_ms: 1
        }
    );
    assert_eq!(
        timeout_entry(
            OpExecPhase::Executing,
            MajorOpKind::PauseSandbox,
            5_000,
            Some(4_999)
        ),
        TimeoutEntry::Poll {
            deadline_ms: 5_000,
            remaining_ms: 1
        }
    );
    assert_eq!(timeout_timer(Some(17u64)), Ok(17));
    assert_eq!(timeout_timer::<u64>(None), Err(InvalidTimerDeadline));
    assert_eq!(timeout_delay_ms(37), 37);
    assert_eq!(timeout_delay_ms(i64::MAX as u128 + 1), i64::MAX);
}

#[test]
fn retry_wake_and_outcome_require_the_confirmed_write() {
    assert_eq!(retry_wake_ms(10, 9), 1);
    assert_eq!(retry_wake_ms(10, 10), 0);
    assert_eq!(retry_wake_ms(i64::MAX, i64::MIN), i64::MAX as u64);
    for (observed, emit, expected) in [
        (Confirmed::Applied(()), true, Outcome::RetryScheduled),
        (Confirmed::Replayed(()), true, Outcome::RetryScheduled),
        (Confirmed::StaleFence, false, Outcome::StaleFence),
        (Confirmed::Superseded, false, Outcome::Superseded),
    ] {
        assert_eq!(observed.confirms_retry(), emit);
        assert_eq!(observed.resolve(Outcome::RetryScheduled), expected);
    }
}

#[derive(Default)]
struct RegisteredCounters(
    Mutex<Vec<(String, Vec<(String, String)>)>>,
    Arc<CountingCounter>,
);

#[derive(Default)]
struct CountingCounter(AtomicU64);

impl metrics::CounterFn for CountingCounter {
    fn increment(&self, value: u64) {
        self.0.fetch_add(value, Ordering::Relaxed);
    }
    fn absolute(&self, value: u64) {
        self.0.fetch_max(value, Ordering::Relaxed);
    }
}

impl metrics::Recorder for RegisteredCounters {
    fn describe_counter(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_gauge(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_histogram(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn register_counter(&self, key: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Counter {
        let labels = key
            .labels()
            .map(|label| (label.key().to_owned(), label.value().to_owned()))
            .collect();
        self.0.lock().unwrap().push((key.name().to_owned(), labels));
        metrics::Counter::from_arc(self.1.clone())
    }
    fn register_gauge(&self, _: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Gauge {
        metrics::Gauge::noop()
    }
    fn register_histogram(
        &self,
        _: &metrics::Key,
        _: &metrics::Metadata<'_>,
    ) -> metrics::Histogram {
        metrics::Histogram::noop()
    }
}

#[test]
fn native_retry_counts_only_a_classified_retry() {
    let counters = RegisteredCounters::default();
    metrics::with_local_recorder(&counters, || {
        native_retry_published(None);
        assert!(counters.0.lock().unwrap().is_empty());
        assert_eq!(counters.1 .0.load(Ordering::Relaxed), 0);
        native_retry_published(Some("pending"));
        assert_eq!(counters.1 .0.load(Ordering::Relaxed), 1);
    });
    assert_eq!(
        *counters.0.lock().unwrap(),
        [(
            "cma_native_create_readiness_retry_total".to_owned(),
            vec![("class".to_owned(), "pending".to_owned())],
        )]
    );
}

#[derive(Debug, thiserror::Error)]
#[error("retained runtime unverified")]
struct TestError;

impl TimeoutError for TestError {
    fn retained_runtime_unverified() -> Self {
        Self
    }
}

struct RecordingPort {
    steps: Mutex<Vec<&'static str>>,
    refreshes: Mutex<VecDeque<Option<u64>>>,
    fence: Confirmed<RollbackCause>,
}

impl Default for RecordingPort {
    fn default() -> Self {
        Self {
            steps: Mutex::default(),
            refreshes: Mutex::new([Some(3), Some(3)].into()),
            fence: Confirmed::Replayed(RollbackCause::Deadline),
        }
    }
}

impl RecordingPort {
    fn record(&self, step: &'static str) {
        self.steps.lock().unwrap().push(step);
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for RecordingPort {
    type Error = TestError;

    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, TestError> {
        self.record("refresh");
        Ok(self
            .refreshes
            .lock()
            .unwrap()
            .pop_front()
            .unwrap()
            .map(|epoch| {
                let mut current = context.clone();
                current.owner_epoch = epoch;
                current
            }))
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, TestError> {
        self.record("fence");
        assert_eq!(cause, None);
        Ok(self.fence)
    }

    async fn schedule_retry(
        &self,
        _: &OperationContext,
        _: i64,
    ) -> Result<Confirmed<()>, TestError> {
        panic!("unexpected retry")
    }

    fn arm_retry_wake(&self, _: Instant, _: i64) {
        panic!("unexpected retry wake");
    }
}

#[tokio::test(start_paused = true)]
async fn phase_b_at_the_wall_deadline_keeps_custody_loss_ahead_of_rollback() {
    let port = RecordingPort::default();
    let context = operation();
    let deadline = context.lease.deadline_at_ms;
    let now = AtomicI64::new(deadline - 1);
    let wall_clock = || now.load(Ordering::Relaxed);
    let guard = FencedTimeoutGuard::new(&port, &wall_clock);

    let outcome = guard
        .run(
            &context,
            async {
                port.record("phase B reports custody lost");
                now.store(deadline, Ordering::Relaxed);
                Err(PhaseBError::CustodyLost)
            },
            async |_: &OperationContext| panic!("lost custody cannot start rollback"),
            async |(): ()| panic!("lost custody cannot publish"),
            async |_: QuiescenceProof, _| panic!("lost custody cannot publish rollback"),
        )
        .await
        .unwrap();

    assert_eq!(outcome, Outcome::Superseded);
    assert_eq!(
        *port.steps.lock().unwrap(),
        ["phase B reports custody lost"],
    );
}

#[tokio::test(start_paused = true)]
async fn elapsed_read_before_wall_deadline_leaves_the_operation_open() {
    let port = RecordingPort::default();
    let context = operation();
    let now = context.lease.deadline_at_ms - 1;
    let clock = || now;
    let guard = FencedTimeoutGuard::new(&port, &clock);
    let outcome = guard
        .run(
            &context,
            std::future::pending::<Result<(), PhaseBError<Duration, Instant>>>(),
            async |_: &OperationContext| panic!("an elapsed read cannot begin rollback"),
            async |(): ()| panic!("an elapsed read cannot publish"),
            async |_: QuiescenceProof, _| panic!("an elapsed read cannot publish rollback"),
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::AwaitingQuiescence);
    assert!(port.steps.lock().unwrap().is_empty());
}

#[tokio::test]
async fn rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication() {
    let port = RecordingPort {
        fence: Confirmed::Replayed(RollbackCause::EffectRefused),
        ..RecordingPort::default()
    };
    let mut context = operation();
    context.lease.phase = OpExecPhase::FencingRollback;
    let guard = FencedTimeoutGuard::new(&port, &|| panic!("rollback must skip the wall sample"));

    let result = guard
        .run(
            &context,
            async { panic!("rollback must skip forward dispatch") },
            async |fenced| {
                port.record("quiescence");
                assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
                Ok(QuiescenceProof::confirm(fenced, evidence(fenced)))
            },
            async |(): ()| panic!("rollback must skip forward publication"),
            async |_: QuiescenceProof, cause| {
                port.record("publish");
                assert_eq!(cause, RollbackCause::EffectRefused);
                Ok(Confirmed::Applied(()))
            },
        )
        .await
        .unwrap();

    assert_eq!(result, Outcome::RolledBack);
    assert_eq!(
        *port.steps.lock().unwrap(),
        ["refresh", "fence", "quiescence", "refresh", "publish"]
    );
}

#[tokio::test]
async fn rollback_driver_stops_before_publication_without_current_proof() {
    let replay = Confirmed::Replayed(RollbackCause::Deadline);
    let before_fence = &["refresh"][..];
    let fenced = &["refresh", "fence"][..];
    let observed = &["refresh", "fence", "quiescence"][..];
    let reread = &["refresh", "fence", "quiescence", "refresh"][..];
    let cases = [
        (
            replay,
            vec![None],
            true,
            Some(Outcome::Superseded),
            before_fence,
        ),
        (
            Confirmed::StaleFence,
            vec![Some(3)],
            true,
            Some(Outcome::StaleFence),
            fenced,
        ),
        (
            Confirmed::Superseded,
            vec![Some(3)],
            true,
            Some(Outcome::Superseded),
            fenced,
        ),
        (
            replay,
            vec![Some(3)],
            false,
            Some(Outcome::AwaitingQuiescence),
            observed,
        ),
        (
            replay,
            vec![Some(3), None],
            true,
            Some(Outcome::Superseded),
            reread,
        ),
        (replay, vec![Some(3), Some(4)], true, None, reread),
    ];

    let mut context = operation();
    context.lease.phase = OpExecPhase::FencingRollback;
    for (fence, refreshes, has_finality, expected, steps) in cases {
        let port = RecordingPort {
            steps: Mutex::default(),
            refreshes: Mutex::new(refreshes.into()),
            fence,
        };
        let guard =
            FencedTimeoutGuard::new(&port, &|| panic!("rollback must skip the wall sample"));
        let outcome = guard
            .run(
                &context,
                async { panic!("rollback must skip forward dispatch") },
                async |fenced| {
                    port.record("quiescence");
                    if has_finality {
                        Ok(Some(
                            QuiescenceProof::confirm(fenced, evidence(fenced)).unwrap(),
                        ))
                    } else {
                        Ok(None)
                    }
                },
                async |(): ()| panic!("rollback must skip forward publication"),
                async |_: QuiescenceProof, _| panic!("refused rollback must skip publication"),
            )
            .await;

        match expected {
            Some(expected) => assert_eq!(outcome.unwrap(), expected),
            None => assert!(matches!(outcome, Err(ExecError::MismatchedProof))),
        }
        assert_eq!(*port.steps.lock().unwrap(), steps);
    }
}

struct RetryPort {
    steps: Mutex<Vec<&'static str>>,
    write: Confirmed<()>,
    start: Instant,
}

impl RetryPort {
    fn record(&self, step: &'static str) {
        self.steps.lock().unwrap().push(step);
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for RetryPort {
    type Error = TestError;

    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, TestError> {
        self.record("refresh");
        Ok(Some(context.clone()))
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        _: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, TestError> {
        panic!("retry cannot enter rollback")
    }

    async fn schedule_retry(
        &self,
        _: &OperationContext,
        ready_at: i64,
    ) -> Result<Confirmed<()>, TestError> {
        self.record("schedule");
        assert_eq!(ready_at, 30);
        Ok(self.write)
    }

    fn arm_retry_wake(&self, wake: Instant, ready_at_ms: i64) {
        self.record("wake");
        assert_eq!(ready_at_ms, 30);
        assert_eq!(wake, self.start + Duration::from_millis(20));
    }
}

#[tokio::test(start_paused = true)]
async fn retry_driver_wakes_only_after_confirmed_store_write() {
    for (write, expected, wake) in [
        (Confirmed::Applied(()), Outcome::RetryScheduled, true),
        (Confirmed::Replayed(()), Outcome::RetryScheduled, true),
        (Confirmed::StaleFence, Outcome::StaleFence, false),
        (Confirmed::Superseded, Outcome::Superseded, false),
    ] {
        let port = RetryPort {
            steps: Mutex::default(),
            write,
            start: Instant::now(),
        };
        let ctx = operation();
        let clock = || {
            port.record("wall");
            10
        };
        let guard = FencedTimeoutGuard::new(&port, &clock);
        let result = guard
            .run(
                &ctx,
                async {
                    port.record("poll");
                    Err(PhaseBError::<Duration, Instant>::RetryAfter(
                        Duration::from_millis(20),
                    ))
                },
                async |_: &OperationContext| panic!("retry cannot check quiescence"),
                async |(): ()| panic!("retry cannot publish"),
                async |_: QuiescenceProof, _| panic!("retry cannot publish rollback"),
            )
            .await
            .unwrap();
        assert_eq!(result, expected);
        let mut steps = vec!["wall", "poll", "wall", "refresh", "schedule"];
        if wake {
            steps.extend(["wall", "wake"]);
        }
        assert_eq!(*port.steps.lock().unwrap(), steps);
    }
    assert_eq!(retry_wake_plan(Some(23u64), 41), Some((23, 41)));
    assert_eq!(retry_wake_plan::<u64>(None, 41), None);
}

struct CheckoutReceipt {
    effect_key: String,
    digest: Vec<u8>,
    detail: String,
}

impl cma_operation_runner::fenced_timeout::RollbackConfirmation for CheckoutReceipt {
    fn observation(&self) -> RollbackObservation<'_> {
        RollbackObservation::StartupWorktree {
            effect_key: &self.effect_key,
            request_digest: &self.digest,
            detail: &self.detail,
        }
    }
}

#[tokio::test]
async fn rollback_driver_uses_typed_startup_checkout_evidence() {
    use cma_operation_runner::fenced_timeout::RollbackConfirmation;
    let mut context = operation();
    context.resource = OperationResource::Agent("agent".into());
    context.lease = ActiveOpLease::successor(
        None,
        "startup".into(),
        MajorOpKind::StartAgent,
        "owner".into(),
        0,
    )
    .unwrap();
    let key = DeterministicKeyTree::new("agent", "startup", 1)
        .supervisor_operation_key("open_agent_complete");
    let receipt = || CheckoutReceipt {
        effect_key: key.to_string(),
        digest: vec![b'A'; 64],
        detail: "modified checkout".into(),
    };
    assert!(!receipt().matches(&context));
    context.lease.phase = OpExecPhase::FencingRollback;
    assert!(receipt().matches(&context));
    let observation = receipt();
    assert_eq!(
        rollback_key_request(&context, observation.observation()),
        Some(QuiescenceKeyFields {
            resource: "agent",
            operation: "startup",
            originating_fence: 1,
            action: "open_agent_complete",
        })
    );
    for exact in [true, false] {
        let port = RecordingPort::default();
        let guard = FencedTimeoutGuard::new(&port, &|| panic!("rollback skips wall clock"));
        let result = guard
            .run(
                &context,
                async { panic!("rollback skips startup dispatch") },
                async |_: &OperationContext| {
                    port.record("quiescence");
                    let mut checkout = receipt();
                    if !exact {
                        checkout.effect_key = context.quiescence_key().to_string();
                    }
                    Ok(Some(checkout))
                },
                async |(): ()| panic!("rollback cannot publish forward"),
                async |checkout: CheckoutReceipt, cause| {
                    port.record("publish");
                    assert_eq!(checkout.effect_key, key.to_string());
                    assert_eq!(cause, RollbackCause::Deadline);
                    Ok(Confirmed::Applied(()))
                },
            )
            .await;
        if exact {
            assert_eq!(result.unwrap(), Outcome::RolledBack);
            assert_eq!(
                *port.steps.lock().unwrap(),
                ["refresh", "fence", "quiescence", "refresh", "publish"]
            );
        } else {
            assert!(matches!(result, Err(ExecError::MismatchedProof)));
            assert_eq!(
                *port.steps.lock().unwrap(),
                ["refresh", "fence", "quiescence", "refresh"]
            );
        }
    }
}

struct TypedStalePort {
    steps: Mutex<Vec<&'static str>>,
    refreshes: Mutex<VecDeque<TimeoutCustodyRefresh<()>>>,
}

#[async_trait::async_trait]
impl TimeoutPersistence for TypedStalePort {
    type Error = TestError;

    async fn refresh_incarnation(
        &self,
        _: &OperationContext,
    ) -> Result<Option<OperationContext>, TestError> {
        panic!("the typed refresh must be used")
    }

    async fn refresh_timeout_custody(
        &self,
        ctx: &OperationContext,
    ) -> Result<TimeoutCustodyRefresh, TestError> {
        self.steps.lock().unwrap().push("refresh");
        Ok(match self.refreshes.lock().unwrap().pop_front().unwrap() {
            TimeoutCustodyRefresh::Current(()) => TimeoutCustodyRefresh::Current(ctx.clone()),
            TimeoutCustodyRefresh::Missing => TimeoutCustodyRefresh::Missing,
            TimeoutCustodyRefresh::StaleFence => TimeoutCustodyRefresh::StaleFence,
        })
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, TestError> {
        assert_eq!(cause, None);
        self.steps.lock().unwrap().push("fence");
        Ok(Confirmed::Replayed(RollbackCause::EffectRefused))
    }

    async fn schedule_retry(
        &self,
        _: &OperationContext,
        _: i64,
    ) -> Result<Confirmed<()>, TestError> {
        panic!("stale custody cannot schedule a retry")
    }
}

#[tokio::test(start_paused = true)]
async fn typed_stale_custody_stops_guard_at_each_refresh() {
    use TimeoutCustodyRefresh::{Current, Missing, StaleFence};
    assert_eq!(
        typed_timeout_refresh(StaleFence::<u64>),
        Err(Outcome::StaleFence)
    );
    assert_eq!(
        typed_timeout_refresh(Missing::<u64>),
        Err(Outcome::Superseded)
    );
    assert_eq!(typed_timeout_refresh(Current(71u64)), Ok(71));
    let executing = operation();
    let mut rollback = executing.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;

    for (context, now, refreshes, expected, expected_steps) in [
        (
            &executing,
            10,
            vec![StaleFence],
            Outcome::StaleFence,
            &["retry", "refresh"][..],
        ),
        (
            &executing,
            executing.lease.deadline_at_ms,
            vec![StaleFence],
            Outcome::StaleFence,
            &["refresh"][..],
        ),
        (
            &rollback,
            10,
            vec![StaleFence],
            Outcome::StaleFence,
            &["refresh"][..],
        ),
        (
            &rollback,
            10,
            vec![Missing],
            Outcome::Superseded,
            &["refresh"][..],
        ),
        (
            &rollback,
            10,
            vec![Current(()), StaleFence],
            Outcome::StaleFence,
            &["refresh", "fence", "finality", "refresh"][..],
        ),
        (
            &rollback,
            10,
            vec![Current(()), Missing],
            Outcome::Superseded,
            &["refresh", "fence", "finality", "refresh"][..],
        ),
    ] {
        let port = TypedStalePort {
            steps: Mutex::default(),
            refreshes: Mutex::new(refreshes.into()),
        };
        let outcome = FencedTimeoutGuard::new(&port, &|| now)
            .run(
                context,
                async {
                    port.steps.lock().unwrap().push("retry");
                    Err(PhaseBError::RetryAfter(Duration::from_millis(20)))
                },
                async |fenced| {
                    port.steps.lock().unwrap().push("finality");
                    Ok(Some(
                        QuiescenceProof::confirm(fenced, evidence(fenced)).unwrap(),
                    ))
                },
                async |(): ()| panic!("there was no forward receipt"),
                async |_: QuiescenceProof, _| panic!("stale custody cannot publish finality"),
            )
            .await
            .unwrap();
        assert_eq!(outcome, expected);
        assert_eq!(*port.steps.lock().unwrap(), expected_steps);
        assert!(port.refreshes.lock().unwrap().is_empty());
    }
}
