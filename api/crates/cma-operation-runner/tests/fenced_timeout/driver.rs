use cma_operation_runner::fenced_timeout::{
    native_retry_published, quiescence_evidence_matches, retry_wake_ms, Confirmed,
    FencedTimeoutGuard, OperationContext, OperationResource, Outcome, QuiescenceAuthority,
    QuiescenceEvidence, QuiescenceProof, QuiescenceTarget, RollbackCause, TimeoutError,
    TimeoutPersistence,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_types::SandboxId;
use std::sync::Mutex;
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

#[derive(Default)]
struct RecordingPort {
    steps: Mutex<Vec<&'static str>>,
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
        Ok(Some(context.clone()))
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, TestError> {
        self.record("fence");
        assert_eq!(cause, None);
        Ok(Confirmed::Replayed(RollbackCause::Deadline))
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

#[tokio::test]
async fn rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication() {
    let port = RecordingPort::default();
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
                assert_eq!(cause, RollbackCause::Deadline);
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
