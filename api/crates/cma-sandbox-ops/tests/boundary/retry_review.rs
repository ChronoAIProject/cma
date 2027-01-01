use cma_sandbox_ops::agent_worker::attempt_timing::ScheduleOutcome;
use cma_sandbox_ops::agent_worker::support::WorkerFailure;
use cma_sandbox_ops::lifecycle_failure::{DetailCode, LifecycleAttempt, Origin, Phase};
use cma_sandbox_ops::retry_rules::*;
use cma_sandbox_ops::work_retry::{agent_class, sandbox_class};
use layer2_core::agent_ownership::OwnershipError;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::work_retry::{WorkRetryClass, WorkRetryFailure};
use layer2_core::sandbox::{AgentStatus, SandboxStatus};

#[test]
fn reported_retry_attempts_rule() {
    use cma_sandbox_ops::work_retry::RetryTelemetry;
    use layer2_core::sandbox::work_retry::WorkRetryDecision;
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime};

    #[derive(Clone)]
    struct RecordingWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for RecordingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let output = Arc::new(Mutex::new(Vec::new()));
    let writer = RecordingWriter(output.clone());
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || writer.clone())
        .finish();
    let mut agent = super::skill_cases::fixture_agent();
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let decision = WorkRetryDecision {
        delay: Duration::from_secs(30),
        parked: true,
    };
    let ready_at = SystemTime::UNIX_EPOCH;
    let failure = WorkRetryFailure::Transient;
    tracing::subscriber::with_default(subscriber, || {
        let unparked = WorkRetryDecision {
            parked: false,
            ..decision
        };
        RetryTelemetry::agent(&agent, failure, unparked, ready_at).published();
        RetryTelemetry::sandbox(&sandbox, failure, unparked, ready_at).published();
        for (agent_attempts, sandbox_attempts) in [
            (0, 4_294_967_295),
            (4_294_967_294, 0),
            (4_294_967_295, 4_294_967_294),
        ] {
            agent.work.attempts = agent_attempts;
            sandbox.work.attempts = sandbox_attempts;
            RetryTelemetry::agent(&agent, failure, decision, ready_at).published();
            RetryTelemetry::sandbox(&sandbox, failure, decision, ready_at).published();
        }
    });

    assert_eq!(retry_publication(false), ("false", false));
    assert_eq!(retry_publication(true), ("true", true));
    let output = output.lock().unwrap();
    let observed: Vec<_> = std::str::from_utf8(&output)
        .unwrap()
        .lines()
        .map(|line| {
            let record: serde_json::Value = serde_json::from_str(line).unwrap();
            let fields = &record["fields"];
            (
                fields["worker"].as_str().unwrap().to_owned(),
                fields["attempts"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        observed
            .iter()
            .map(|(worker, attempts)| (worker.as_str(), *attempts))
            .collect::<Vec<_>>(),
        [
            ("agent", 1),
            ("sandbox", 4_294_967_295),
            ("agent", 4_294_967_295),
            ("sandbox", 1),
            ("agent", 4_294_967_295),
            ("sandbox", 4_294_967_295),
        ],
    );
}

#[test]
fn removal_delay_rule() {
    assert_eq!(removal_delay_nanos(10_000_000_000, 4), 160_000_000_000);
    assert_eq!(removal_delay_nanos(30_000_000_000, 0), 30_000_000_000);
    assert_eq!(
        removal_delay_nanos(30_000_000_001, u32::MAX),
        300_000_000_000
    );
    assert_eq!(removal_delay_nanos(u128::MAX, u32::MAX), u128::MAX);
}

#[test]
fn retry_minimum_rule() {
    assert_eq!(retry_minimum(1, 0, true, true), 30_000_000_000);
    assert_eq!(retry_minimum(1, 4, false, true), 16);
    assert_eq!(retry_minimum(1, 4, false, false), 1);
}

#[test]
fn apply_retry_floor_rule() {
    assert_eq!(apply_retry_floor(30, None), (30, false));
    assert_eq!(apply_retry_floor(30, Some((1, true))), (30, true));
    assert_eq!(apply_retry_floor(30, Some((45, false))), (45, false));
}

#[test]
fn retry_duration_keeps_seconds_and_subseconds() {
    use std::time::Duration;

    assert_eq!(retry_duration_parts(2_000_000_003), (2, 3));
    assert_eq!(
        retry_duration_parts(Duration::MAX.as_nanos()),
        (u64::MAX, 999_999_999)
    );
    assert_eq!(retry_duration_parts(Duration::MAX.as_nanos() + 1), (0, 0));
}

#[test]
fn waiting_failure_rule() {
    assert_eq!(
        WorkerFailure::retryable("agent_parent_not_ready", "fixture").retry_kind(),
        WorkRetryFailure::Waiting
    );
    assert_eq!(
        WorkerFailure::retryable("agent_parent_not_ready_extra", "fixture").retry_kind(),
        WorkRetryFailure::Transient
    );
}

#[test]
fn manual_hold_rule() {
    assert!(manual_hold("raced", true));
    assert!(!manual_hold("raced", false));
    assert!(!manual_hold("deadline", true));
}

#[test]
fn diagnostic_identity_rule() {
    assert!(diagnostic_identity(512, 512, true));
    assert!(!diagnostic_identity(513, 512, true));
    assert!(!diagnostic_identity(0, 512, true));
    assert!(!diagnostic_identity(1, 512, false));
    assert!(diagnostic_identity(8192, 8192, true));
    assert!(!diagnostic_identity(8193, 8192, true));
}

#[test]
fn workspace_wait_retry_rule() {
    assert_eq!(workspace_wait_retry(None, 7), Some(7));
    assert_eq!(workspace_wait_retry(Some(5), 7), None);
}

#[test]
fn workspace_wait_read_rule() {
    let attempt = LifecycleAttempt::new(Phase::Execution, None).with_workspace_wait_revision(8);
    assert_eq!(attempt.workspace_wait_revision(), Some(8));
    attempt.continuation(1);
    assert_eq!(attempt.workspace_wait_revision(), None);
}

#[test]
fn detail_flags_rule() {
    assert_eq!(detail_flags(true, false), (false, false));
    assert_eq!(detail_flags(false, true), (false, true));
    assert_eq!(detail_flags(false, false), (true, false));
}

#[test]
fn store_detail_rule() {
    let attempt = LifecycleAttempt::new(Phase::Discovery, None);
    for (origin, detail, expected) in [
        (
            Origin::Discovery,
            "discovery deadline",
            DetailCode::DiscoveryDeadline,
        ),
        (
            Origin::Execute,
            "discovery deadline",
            DetailCode::Suppressed,
        ),
        (
            Origin::Execute,
            "Agent startup MongoDB WriteConflict (112)",
            DetailCode::StartupWriteConflict,
        ),
        (
            Origin::Execute,
            "Agent startup MongoDB WriteConflict (112): fixture",
            DetailCode::Suppressed,
        ),
    ] {
        let failure = attempt.store(origin, SandboxStoreError::Unavailable(detail.into()));
        assert_eq!(failure.observation.detail_code, expected);
    }
}

#[test]
fn ownership_detail_rule() {
    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    for (origin, expected) in [
        (Origin::Handoff, DetailCode::ReceiverRevocationUnconfirmed),
        (Origin::OwnershipAcquire, DetailCode::Suppressed),
    ] {
        let failure = attempt.ownership(
            origin,
            OwnershipError::Unavailable("receiving runtime revocation failed".into()),
        );
        assert_eq!(failure.observation.detail_code, expected);
    }
}

#[test]
fn hold_sample_reason_rule() {
    assert_eq!(hold_sample_reason("raced"), Some(HoldSampleReason::Raced));
    assert_eq!(hold_sample_reason("race"), None);
    assert_eq!(
        hold_sample_reason("deadline"),
        Some(HoldSampleReason::Deadline)
    );
}

#[test]
fn agent_maintenance_rule() {
    assert_eq!(
        agent_class(AgentStatus::Deleting),
        WorkRetryClass::Maintenance
    );
    assert_eq!(
        agent_class(AgentStatus::Stopping),
        WorkRetryClass::Maintenance
    );
    assert_eq!(
        agent_class(AgentStatus::Stopped),
        WorkRetryClass::Interactive
    );
}

#[test]
fn sandbox_interactive_rule() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.status = SandboxStatus::Reviving;
    assert_eq!(sandbox_class(&sandbox), WorkRetryClass::Interactive);
    sandbox.status = SandboxStatus::Provisioning;
    assert_eq!(sandbox_class(&sandbox), WorkRetryClass::Interactive);
    sandbox.status = SandboxStatus::Pausing;
    assert_eq!(sandbox_class(&sandbox), WorkRetryClass::Maintenance);
}

#[test]
fn schedule_outcome_rule() {
    assert_eq!(
        schedule_outcome(Some(ScheduleOutcome::Idle), true),
        "pacing_hold"
    );
    assert_eq!(schedule_outcome(Some(ScheduleOutcome::Idle), false), "idle");
    assert_eq!(
        schedule_outcome(Some(ScheduleOutcome::Completed), true),
        "completed"
    );
    assert_eq!(schedule_outcome(None, true), "error");
}

#[test]
fn store_outcome_rule() {
    use cma_sandbox_ops::reconciliation_diagnostics::store_outcome;
    use layer3_adapter::binding_diagnostics::Outcome;
    assert!(matches!(store_outcome(&Ok(())), Outcome::Complete));
    assert!(matches!(
        store_outcome(&Err::<(), _>(SandboxStoreError::Conflict)),
        Outcome::Conflict
    ));
    assert!(matches!(
        store_outcome(&Err::<(), _>(SandboxStoreError::Unavailable(
            "fixture".into()
        ))),
        Outcome::Unavailable
    ));
}

#[test]
fn loss_label_rule() {
    assert_eq!(loss_label(LossKind::Superseded), "superseded");
    assert_eq!(
        loss_label(LossKind::RecoveryScheduled),
        "recovery_scheduled"
    );
    assert_eq!(loss_label(LossKind::Error), "error");
}

#[test]
fn hold_contribution_rule() {
    assert_eq!(
        hold_contribution(true, true, true),
        HoldContribution::Matching
    );
    assert_eq!(
        hold_contribution(true, false, true),
        HoldContribution::Reject
    );
    assert_eq!(
        hold_contribution(true, true, false),
        HoldContribution::Reject
    );
    assert_eq!(
        hold_contribution(false, false, false),
        HoldContribution::Unrelated
    );
}

#[test]
fn terminated_diagnostic_rule() {
    use cma_sandbox_ops::lifecycle_failure::CauseClass;
    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    let panic = attempt.terminated(true);
    assert_eq!(panic.cause_class, CauseClass::TaskPanicked);
    assert_eq!(panic.detail_code, DetailCode::Suppressed);
    assert!(panic.detail_suppressed);
    let cancelled = attempt.terminated(false);
    assert_eq!(cancelled.cause_class, CauseClass::TaskCancelled);
    assert_eq!(cancelled.detail_code, DetailCode::NotApplicable);
    assert!(!cancelled.detail_suppressed);
}

#[test]
fn lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence() {
    use cma_sandbox_ops::lifecycle_failure::CauseClass;
    use layer2_core::{
        agent_ownership::OwnershipError,
        sandbox::store::{AgentWorkClaimDetail, AgentWorkClaimError, SandboxStoreError},
    };

    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    let exhausted = AgentWorkClaimDetail::WorkspaceWaitParentFenceExhausted { revision: 7 };
    let conflict = attempt.claim(AgentWorkClaimError::with_detail(
        SandboxStoreError::Conflict,
        exhausted,
    ));
    assert_eq!(conflict.observation.origin, Origin::Claim);
    assert_eq!(conflict.observation.cause_class, CauseClass::StoreConflict);
    assert_eq!(conflict.observation.detail_code, DetailCode::NotApplicable);
    assert!(!conflict.observation.detail_retained);
    assert!(!conflict.observation.detail_suppressed);
    assert_eq!(conflict.workspace_wait_retry_revision, None);
    assert_eq!(conflict.into_compatibility(), SandboxStoreError::Conflict);

    let source = SandboxStoreError::Unavailable("private detail".into());
    let initial = attempt.claim(AgentWorkClaimError::with_detail(source.clone(), exhausted));
    assert_eq!(initial.workspace_wait_retry_revision, Some(7));
    assert_eq!(
        initial.observation.detail_code,
        DetailCode::WorkspaceWaitParentFenceExhausted
    );
    assert!(initial.observation.detail_retained);
    assert_eq!(initial.into_compatibility(), source.clone());
    let repeated = attempt.with_workspace_wait_revision(5);
    let repeated_failure = repeated.claim(AgentWorkClaimError::with_detail(source, exhausted));
    assert_eq!(repeated_failure.workspace_wait_retry_revision, None);

    let text = "receiving runtime revocation failed";
    let handoff = repeated.ownership(Origin::Handoff, OwnershipError::Unavailable(text.into()));
    let json = serde_json::to_value(&handoff.observation).unwrap();
    assert_eq!(json["origin"], "handoff");
    assert_eq!(json["cause_class"], "ownership_unavailable");
    assert_eq!(json["detail_code"], "receiver_revocation_unconfirmed");
    assert_eq!(json["detail_retained"], true);
    assert_eq!(handoff.into_compatibility(), SandboxStoreError::Conflict);
    let acquire = repeated.ownership(
        Origin::OwnershipAcquire,
        OwnershipError::Unavailable(text.into()),
    );
    assert_eq!(acquire.observation.detail_code, DetailCode::Suppressed);
    assert!(!acquire.observation.detail_retained);
    assert!(acquire.observation.detail_suppressed);
}
