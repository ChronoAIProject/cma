use cma_operation_runner::agent_ownership::acquisition_ops::AcquisitionCasOutcome;
use cma_operation_runner::work_telemetry::{
    admission_outcome_label, admission_write_family, cas_acquisition_outcome, describe_cas_counter,
    initialize_terminal_metrics, record_cas, record_terminal_publication, terminal_clock_covers,
    terminal_observed_delay, transaction_external_call_count, transaction_outcome_label,
    AdmissionMetrics, AdmissionOutcome, AdmissionWriteEvent, CasOutcome, CasWorker,
    TerminalOutcome, Transaction, TransactionOutcome, TransactionPhase,
};
use cma_operation_runner::work_telemetry::{
    admission_setup_origin_matches, admission_setup_writer, record_admission_writer_commit,
    AdmissionTurnOrigin, AdmissionWriterCommit, AdmissionWriterLog,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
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
fn transaction_operation_and_phase_keep_their_metric_labels() {
    use MajorOpKind::*;
    use TransactionPhase::{Admission, Commit, Rollback};

    let operations = [
        (ClaimPreparedSandbox, "claim_prepared_sandbox"),
        (ProvisionSandbox, "provision_sandbox"),
        (CreateWorkspace, "create_workspace"),
        (RemoveWorkspace, "remove_workspace"),
        (StartAgent, "start_agent"),
        (Turn, "turn"),
        (StopAgent, "stop_agent"),
        (RestartAgent, "restart_agent"),
        (DeleteAgent, "delete_agent"),
        (PauseSandbox, "pause_sandbox"),
        (ReviveSandbox, "revive_sandbox"),
        (UpdateSandboxImage, "update_sandbox_image"),
        (RetireSandbox, "retire_sandbox"),
    ];
    let phases = [(Admission, "a"), (Commit, "c"), (Rollback, "r")];
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        for (operation, _) in operations {
            for (phase, _) in phases {
                Transaction::begin(operation, phase).finish(TransactionOutcome::Committed);
            }
        }
    });
    let output = handle.render();
    let series: Vec<_> = output
        .lines()
        .filter(|line| line.starts_with("cma_lifecycle_transaction_seconds_count{"))
        .collect();
    assert_eq!(series.len(), operations.len() * phases.len());
    for (_, operation) in operations {
        for (_, phase) in phases {
            let operation = format!("operation=\"{operation}\"");
            let phase = format!("phase=\"{phase}\"");
            assert!(series.iter().any(|line| {
                line.contains(&operation) && line.contains(&phase) && line.ends_with("} 1")
            }));
        }
    }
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

#[test]
fn terminal_metrics_count_only_ordered_observation_delays() {
    let epoch = "1970-01-01T00:00:00Z";
    let later = "1970-01-01T00:00:05Z";
    assert_eq!(terminal_observed_delay(later, 6.5), Some(1.5));
    assert_eq!(terminal_observed_delay(later, 5.0), Some(0.0));
    assert_eq!(terminal_observed_delay(later, 4.99), None);
    assert_eq!(terminal_observed_delay(epoch, f64::NAN), None);
    assert_eq!(
        terminal_observed_delay(epoch, f64::INFINITY),
        Some(f64::INFINITY)
    );
    assert_eq!(terminal_observed_delay("invalid", 6.5), None);
    assert_eq!(
        terminal_observed_delay(epoch, -0.0).unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert!(!terminal_clock_covers(
        f64::INFINITY.to_bits(),
        f64::INFINITY.to_bits()
    ));
    for observed in [0.0_f64, 1.0, 5.0, f64::MAX] {
        for committed in [
            f64::NAN,
            f64::NEG_INFINITY,
            -1.0,
            -0.0,
            0.0,
            5.0,
            6.5,
            f64::INFINITY,
        ] {
            assert_eq!(
                terminal_clock_covers(observed.to_bits(), committed.to_bits()),
                committed >= observed
            );
        }
    }

    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        initialize_terminal_metrics();
        let initialized = handle.render();
        for outcome in ["completed", "failed", "cancelled"] {
            let outcome = format!("outcome=\"{outcome}\"");
            for confirmation in ["committed", "reconciled"] {
                let confirmation = format!("confirmation=\"{confirmation}\"");
                assert!(initialized.lines().any(|line| {
                    line.starts_with("cma_terminal_publications_total{")
                        && line.contains(&outcome)
                        && line.contains(&confirmation)
                        && line.ends_with("} 0")
                }));
            }
            assert!(initialized.lines().any(|line| {
                line.starts_with("cma_terminal_native_timestamp_missing_total{")
                    && line.contains(&outcome)
                    && line.ends_with("} 0")
            }));
        }
        assert!(initialized
            .lines()
            .any(|line| line == "cma_terminal_timestamp_invalid_total 0"));
        record_terminal_publication(TerminalOutcome::Completed, later, "committed", 6.5);
        record_terminal_publication(TerminalOutcome::Cancelled, "invalid", "reconciled", 6.5);
        record_terminal_publication(TerminalOutcome::Failed, later, "committed", 4.9);
    });
    let output = handle.render();
    for (label, confirmation) in [
        ("completed", "committed"),
        ("cancelled", "reconciled"),
        ("failed", "committed"),
    ] {
        let outcome = format!("outcome=\"{label}\"");
        assert!(output.lines().any(|line| {
            line.starts_with("cma_terminal_publications_total{")
                && line.contains(&outcome)
                && line.contains(&format!("confirmation=\"{confirmation}\""))
                && line.ends_with("} 1")
        }));
        assert!(output.lines().any(|line| {
            line.starts_with("cma_terminal_native_timestamp_missing_total{")
                && line.contains(&outcome)
                && line.ends_with("} 1")
        }));
    }
    assert!(output
        .lines()
        .any(|line| line == "cma_terminal_timestamp_invalid_total 2"));
    assert!(output.lines().any(|line| {
        line.starts_with("cma_terminal_observation_to_commit_seconds_count{")
            && line.contains("outcome=\"completed\"")
            && line.ends_with("} 1")
    }));
}

#[test]
fn admission_write_events_require_the_actual_turn_and_status() {
    use AdmissionWriteEvent as Event;
    for (event, label) in [
        (Event::RuntimeMetadataChanged, "runtime_metadata"),
        (Event::ModeChanged, "runtime_mode"),
        (Event::ConfigOptionsSet, "runtime_configuration"),
        (Event::AvailableCommandsSet, "runtime_commands"),
        (Event::RefreshContextDelivery, "managed_context"),
        (Event::UpdateSettingsDelivery, "settings"),
        (Event::FirstMessageChanged, "first_message"),
        (Event::TurnStarted, "turn_started"),
        (Event::ConversationOpened, "publish_connection"),
    ] {
        assert_eq!(admission_write_family(event, None), Some(label));
        assert_eq!(admission_write_family(event, Some(7)), Some(label));
    }
    assert_eq!(
        admission_write_family(Event::Usage, None),
        Some("idle_usage")
    );
    assert_eq!(admission_write_family(Event::Usage, Some(0)), None);
    assert_eq!(admission_write_family(Event::Other, None), None);
    for (from, to, expected) in [
        (
            AgentStatus::Starting,
            AgentStatus::Ready,
            Some("publish_ready"),
        ),
        (
            AgentStatus::Restarting,
            AgentStatus::Ready,
            Some("publish_ready"),
        ),
        (AgentStatus::Paused, AgentStatus::Ready, None),
        (AgentStatus::Starting, AgentStatus::Working, None),
    ] {
        assert_eq!(
            admission_write_family(Event::StatusChanged { from, to }, Some(7)),
            expected
        );
    }
}

#[test]
fn admission_writer_trace_keeps_exact_origin_and_log_order() {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};
    use AdmissionWriteEvent as Event;

    struct TraceOutput(Arc<Mutex<Vec<u8>>>);
    impl Write for TraceOutput {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    assert!(admission_setup_writer("onboarding_setup"));
    assert!(!admission_setup_writer("onboarding"));
    for (active, sequence, origin, expected) in [
        (Some(7), 7, "command:", true),
        (Some(7), 7, "command:猫", true),
        (Some(7), 7, "command", false),
        (Some(7), 7, "command/fixture", false),
        (Some(7), 8, "command:fixture", false),
        (None, 0, "command:fixture", false),
    ] {
        assert_eq!(
            admission_setup_origin_matches(active, sequence, origin.as_bytes()),
            expected
        );
    }

    let output = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer({
            let output = Arc::clone(&output);
            move || TraceOutput(Arc::clone(&output))
        })
        .finish();
    let data = [
        (4, Event::Other, None),
        (5, Event::TurnStarted, Some((8, "command:wrong-turn"))),
        (6, Event::TurnStarted, Some((7, "not-a-command"))),
        (7, Event::TurnStarted, Some((7, "command:first"))),
        (8, Event::TurnStarted, Some((7, "command:later"))),
        (9, Event::ModeChanged, None),
    ];
    let commit = |revision| AdmissionWriterCommit {
        agent: "agent-fixture",
        previous_revision: 11,
        revision,
        last_seq: 19,
        active_turn: Some(7),
        writer: "onboarding_setup",
        confirmation: "committed",
    };
    let logs = || {
        data.into_iter()
            .map(|(sequence, event, origin)| AdmissionWriterLog {
                sequence,
                event,
                turn_origin: origin
                    .map(|(sequence, origin)| AdmissionTurnOrigin { sequence, origin }),
            })
    };
    tracing::subscriber::with_default(subscriber, || {
        let outside_revision =
            logs().inspect(|_| panic!("wrong revision must not inspect log rows"));
        record_admission_writer_commit(commit(13), outside_revision);
        record_admission_writer_commit(commit(12), logs().take(1));
        record_admission_writer_commit(commit(12), logs());
    });

    let bytes = output.lock().unwrap();
    let trace = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(trace.lines().count(), 1, "{trace}");
    for field in [
        "agent_hash=037082b86e604786e5a2b6a17dd0f1f27367456a6609a2f42d92a56abb51f3d1",
        "previous_agent_revision=11",
        "committed_agent_revision=12",
        "first_log_seq=Some(4)",
        "committed_last_seq=19",
        "active_turn=Some(7)",
        "a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e",
        "families=[\"runtime_mode\", \"turn_started\"]",
        "confirmation=\"committed\"",
    ] {
        assert!(trace.contains(field), "missing {field} from {trace}");
    }
}
