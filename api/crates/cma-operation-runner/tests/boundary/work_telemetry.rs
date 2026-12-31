use cma_operation_runner::agent_ownership::acquisition_ops::AcquisitionCasOutcome;
use cma_operation_runner::work_telemetry::{
    admission_outcome_label, cas_acquisition_outcome, describe_cas_counter, record_cas,
    transaction_external_call_count, transaction_outcome_label, AdmissionMetrics, AdmissionOutcome,
    CasOutcome, CasWorker, Transaction, TransactionOutcome, TransactionPhase,
};
use cma_sandbox_domain::lease::MajorOpKind;
use mongodb::{
    bson::{self, doc},
    error::{Error, ErrorKind, WriteFailure},
};

#[test]
fn conditional_write_metrics_preserve_worker_and_driver_result() {
    use CasOutcome::{Applied, Other, StaleFence, Superseded, Unknown, WriteConflict};

    for (input, expected) in [
        (AcquisitionCasOutcome::Applied, Applied),
        (AcquisitionCasOutcome::StaleFence, StaleFence),
        (AcquisitionCasOutcome::WriteConflict, WriteConflict),
        (AcquisitionCasOutcome::Unknown, Unknown),
        (AcquisitionCasOutcome::Other, Other),
    ] {
        assert_eq!(cas_acquisition_outcome(input), expected);
    }
    for (code, expected) in [(111, Other), (112, WriteConflict), (113, Other)] {
        let receipt = doc! {"code": code, "errmsg": "fixture"};
        let command = ErrorKind::Command(bson::deserialize_from_document(receipt.clone()).unwrap());
        let write = ErrorKind::Write(WriteFailure::WriteError(
            bson::deserialize_from_document(receipt).unwrap(),
        ));
        assert_eq!(CasOutcome::from_mongo(&command.into()), expected);
        assert_eq!(CasOutcome::from_mongo(&write.into()), expected);
    }
    let concern = ErrorKind::Write(WriteFailure::WriteConcernError(
        bson::deserialize_from_document(doc! {"code": 112, "errmsg": "fixture"}).unwrap(),
    ));
    let io = ErrorKind::from(std::io::ErrorKind::TimedOut);
    assert_eq!(CasOutcome::from_mongo(&concern.into()), Unknown);
    assert_eq!(CasOutcome::from_mongo(&io.into()), Unknown);
    assert_eq!(CasOutcome::from_mongo(&Error::custom("fixture")), Other);

    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let cases = [
        (CasWorker::Sandbox, Applied, "sandbox", "applied"),
        (CasWorker::Workspace, StaleFence, "workspace", "stale_fence"),
        (CasWorker::Agent, Superseded, "agent", "superseded"),
        (CasWorker::Outbox, Unknown, "outbox", "unknown"),
        (
            CasWorker::Ownership,
            WriteConflict,
            "ownership",
            "write_conflict",
        ),
        (CasWorker::Reconciliation, Other, "reconciliation", "other"),
    ];
    metrics::with_local_recorder(&recorder, || {
        describe_cas_counter();
        for (worker, outcome, _, _) in cases {
            record_cas(worker, outcome);
        }
    });
    let output = handle.render();
    let series: Vec<_> = output
        .lines()
        .filter(|line| line.starts_with("cma_lifecycle_cas_attempts_total{"))
        .collect();
    assert_eq!(series.len(), cases.len());
    for (_, _, worker, outcome) in cases {
        let worker = format!("worker=\"{worker}\"");
        let outcome = format!("outcome=\"{outcome}\"");
        assert!(series.iter().any(|line| {
            line.contains(&worker) && line.contains(&outcome) && line.ends_with("} 1")
        }));
    }
}

#[test]
fn transaction_metrics_keep_every_outcome_and_count() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let statuses = [
        (None, "cancelled"),
        (Some(TransactionOutcome::Committed), "committed"),
        (Some(TransactionOutcome::ConfirmedByReadback), "reconciled"),
        (Some(TransactionOutcome::Refused), "refused"),
        (Some(TransactionOutcome::Aborted), "aborted"),
        (Some(TransactionOutcome::Unconfirmed), "unconfirmed"),
    ];
    assert_eq!(transaction_external_call_count(0), 1);
    assert_eq!(transaction_external_call_count(u64::MAX - 1), u64::MAX);
    assert_eq!(transaction_external_call_count(u64::MAX), u64::MAX);

    metrics::with_local_recorder(&recorder, || {
        for (outcome, label) in statuses {
            assert_eq!(transaction_outcome_label(outcome), label);
            let mut transaction =
                Transaction::begin(MajorOpKind::CreateWorkspace, TransactionPhase::Commit);
            transaction.external_io_attempted();
            transaction.external_io_attempted();
            if let Some(outcome) = outcome {
                transaction.finish(outcome);
            }
        }
    });

    let output = handle.render();
    for (_, label) in statuses {
        let outcome = format!("outcome=\"{label}\"");
        assert!(output.lines().any(|line| {
            line.starts_with("cma_lifecycle_transaction_seconds_count{")
                && line.contains("operation=\"create_workspace\"")
                && line.contains("phase=\"c\"")
                && line.contains(&outcome)
                && line.ends_with("} 1")
        }));
    }
    assert!(output.lines().any(|line| {
        line.starts_with("cma_lifecycle_transaction_external_io_total{")
            && line.contains("operation=\"create_workspace\"")
            && line.contains("phase=\"c\"")
            && line.ends_with("} 12")
    }));
}

#[test]
fn admission_metrics_use_the_last_exact_outcome() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let statuses = [
        (AdmissionOutcome::Cancelled, "cancelled"),
        (AdmissionOutcome::Confirmed, "confirmed"),
        (AdmissionOutcome::Created, "created"),
        (AdmissionOutcome::Existing, "existing"),
        (AdmissionOutcome::Unconfirmed, "unconfirmed"),
        (
            AdmissionOutcome::Rejected("fixture_refusal"),
            "fixture_refusal",
        ),
    ];
    metrics::with_local_recorder(&recorder, || {
        for (outcome, label) in statuses {
            assert_eq!(admission_outcome_label(outcome), label);
            let mut admission = AdmissionMetrics::new("reserve_command");
            if !matches!(outcome, AdmissionOutcome::Cancelled) {
                admission.observe(AdmissionOutcome::Rejected("overwritten"));
                admission.observe(outcome);
            }
        }
    });
    let output = handle.render();
    assert!(!output.contains("overwritten"));
    for (_, label) in statuses {
        let outcome = format!("outcome=\"{label}\"");
        for series in [
            "cma_admission_attempts_total{",
            "cma_admission_seconds_count{",
        ] {
            assert!(output.lines().any(|line| {
                line.starts_with(series)
                    && line.contains("operation=\"reserve_command\"")
                    && line.contains(&outcome)
                    && line.ends_with("} 1")
            }));
        }
    }
}
