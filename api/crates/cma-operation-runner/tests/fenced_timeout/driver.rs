use cma_operation_runner::fenced_timeout::{
    native_retry_published, quiescence_evidence_matches, retry_wake_ms, Confirmed, ExecError,
    FencedTimeoutGuard, OperationContext, OperationResource, Outcome, PhaseBError,
    QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, QuiescenceTarget, RollbackCause,
    TimeoutError, TimeoutPersistence,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_types::SandboxId;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicI64, Ordering},
        Mutex,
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
struct RegisteredCounters(Mutex<Vec<(String, Vec<(String, String)>)>>);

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
        metrics::Counter::noop()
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
        native_retry_published(Some("pending"));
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
