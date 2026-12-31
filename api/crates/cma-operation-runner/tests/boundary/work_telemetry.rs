use cma_operation_runner::agent_ownership::acquisition_ops::AcquisitionCasOutcome;
use cma_operation_runner::work_telemetry::{
    cas_acquisition_outcome, describe_cas_counter, record_cas, CasOutcome, CasWorker,
};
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
