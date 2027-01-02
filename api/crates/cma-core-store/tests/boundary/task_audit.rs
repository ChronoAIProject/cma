use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::task_audit::{
    cli_rules::*, cohort_rules::*, evidence_rules::*, rules::*, Selection,
};

#[test]
fn configuration_cap_counts_utf8_bytes() {
    assert!(audit_selection_input(512));
    assert!(!audit_selection_input(513));
    let config = format!("null{}", " ".repeat(508));
    assert!(Selection::from_lookup(&mut |_| Ok(Some(config.clone())))
        .unwrap()
        .is_none());
    let extended = config + " ";
    assert!(Selection::from_lookup(&mut |_| Ok(Some(extended.clone()))).is_err());
    assert!(!audit_selection_input("é".repeat(257).len()));
}

#[test]
fn parsed_timestamp_requires_an_exact_utc_round_trip() {
    let utc = "2026-01-01T00:00:00Z";
    assert_eq!(audit_timestamp(5, "2026-01-01T00:00:00+00:00", utc), None);
    assert_eq!(audit_timestamp(5, utc, utc), Some(5));
    let selection = Selection {
        from: "2026-01-01T00:00:00+00:00".into(),
        to: None,
        overdue_seconds: 60,
    };
    assert_eq!(selection.bounds(u64::MAX / 2), Err("invalid_selection"));
}

#[test]
fn cohort_rejects_invalid_ranges_before_observation() {
    assert_eq!(audit_bounds(10, Some(10), 60, 9), AuditBounds::Invalid);
    assert_eq!(audit_bounds(10, None, 59, 9), AuditBounds::Invalid);
    assert_eq!(audit_bounds(10, None, 604_801, 9), AuditBounds::Invalid);
    assert_eq!(audit_bounds(10, None, 60, 9), AuditBounds::NotStarted);
    assert_eq!(
        audit_bounds(10, None, 604_800, 10),
        AuditBounds::Read {
            from: 10,
            through: 10
        }
    );
    assert_eq!(
        audit_bounds(10, Some(20), 60, 30),
        AuditBounds::Read {
            from: 10,
            through: 20
        }
    );
}

#[test]
fn only_verified_and_receipt_results_are_terminal() {
    use cma_core_store::task_audit::Entry;

    let mut entry = Entry::invalid("opaque-id");
    assert!(!entry.has_terminal());
    for result in ["verified_terminal", "receipt_terminal"] {
        entry.result = result;
        assert!(entry.has_terminal());
    }
    entry.result = "unfinished";
    assert!(!entry.has_terminal());
}

#[test]
fn report_selects_exceptions_and_ignores_terminal_ages() {
    use cma_core_store::task_audit::{Entry, Report};

    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: None,
        overdue_seconds: 60,
    };
    let mut report = Report::new(selection, 8, 9, 10, 4);
    for (id, result, age, overdue) in [
        ("terminal", "verified_terminal", Some(1000), false),
        ("normal", "unfinished", Some(7), false),
        ("slow", "unfinished", Some(90), true),
        ("invalid", "invalid_record", None, false),
    ] {
        let mut entry = Entry::invalid(id);
        entry.result = result;
        entry.age_seconds = age;
        entry.overdue = overdue;
        report.push(entry);
    }
    assert_eq!(report.overdue, 1);
    assert_eq!(
        report
            .exceptions
            .iter()
            .map(|entry| entry.command_id.as_str())
            .collect::<Vec<_>>(),
        ["slow", "invalid"]
    );
    assert!(report
        .metrics()
        .contains("cma_task_cohort_unfinished_oldest_age_seconds{window=\"release\"} 90"));
}

#[test]
fn report_increments_each_present_bucket_and_preserves_the_counter_limit() {
    use cma_core_store::task_audit::{Entry, Report};

    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: None,
        overdue_seconds: 60,
    };
    let mut report = Report::new(selection, 8, 9, 10, 2);
    report.classes.insert("invalid_record", u64::MAX - 2);
    report.overdue = u64::MAX - 1;

    let mut overdue = Entry::invalid("older");
    overdue.status = Some("queued");
    overdue.age_seconds = Some(60);
    overdue.overdue = true;
    report.push(overdue);
    report.push(Entry::invalid("newer"));

    assert_eq!(report.classes["invalid_record"], u64::MAX);
    let metrics = report.metrics();
    assert!(metrics
        .lines()
        .any(|line| line == "cma_task_cohort_tasks{window=\"release\",status=\"queued\"} 1"));
    assert!(metrics
        .lines()
        .any(|line| line == "cma_task_cohort_tasks{window=\"release\",status=\"in_progress\"} 0"));
    assert_eq!(report.overdue, u64::MAX);
    assert_eq!(report.exceptions[0].command_id, "older");
    assert_eq!(report.exceptions[1].command_id, "newer");
    assert_eq!(audit_counter_next(u64::MAX, true), None);
    assert_eq!(audit_counter_next(u64::MAX, false), Some(u64::MAX));

    let overflow = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        report.push(Entry::invalid("overflow"));
    }));
    let original = std::panic::catch_unwind(|| std::hint::black_box(u64::MAX) + 1);
    match original {
        Ok(wrapped) => {
            assert!(overflow.is_ok());
            assert_eq!(report.classes["invalid_record"], wrapped);
        }
        Err(_) => {
            assert!(overflow.is_err());
            assert_eq!(report.classes["invalid_record"], u64::MAX);
            assert_eq!(report.exceptions.len(), 2);
        }
    }
}

#[test]
fn report_age_starts_at_the_admission_clock() {
    assert_eq!(audit_observed_age(11, 10), 0);
    assert_eq!(audit_observed_age(11, 11), 0);
    assert_eq!(audit_observed_age(10, 17), 7);
    assert_eq!(audit_observed_age(0, u64::MAX), u64::MAX);
}

#[test]
fn only_known_nonterminal_ages_at_the_threshold_are_overdue() {
    assert!(!audit_overdue("unfinished", Some(59), 60));
    assert!(audit_overdue("unfinished", Some(60), 60));
    assert!(audit_overdue("invalid_record", Some(60), 60));
    assert!(!audit_overdue("unfinished", None, 0));
    assert!(!audit_overdue("verified_terminal", Some(90), 60));
    assert!(!audit_overdue("receipt_terminal", Some(90), 60));
}

#[test]
fn only_nonzero_exceptional_classes_mark_metrics_incomplete() {
    assert!(!audit_metrics_incomplete("invalid_record", 0));
    assert!(audit_metrics_incomplete("invalid_record", 1));
    for ordinary in ["unfinished", "verified_terminal", "receipt_terminal"] {
        assert!(!audit_metrics_incomplete(ordinary, u64::MAX));
    }
}

#[test]
fn audit_sampling_keeps_the_ten_second_timeout_budget() {
    assert_eq!(audit_sample_deadline(), 10);
}

#[test]
fn audit_sampling_keeps_payload_and_maps_the_deadline_to_timeout() {
    let success = audit_sample_outcome(Some(Ok(19)));
    assert_eq!((success.outcome, success.result), ("success", Ok(19)));
    let refused = audit_sample_outcome::<u64>(Some(Err("driver")));
    assert_eq!((refused.outcome, refused.result), ("driver", Err("driver")));
    let late = audit_sample_outcome::<u64>(None);
    assert_eq!((late.outcome, late.result), ("timeout", Err("timeout")));
}

#[test]
fn each_evidence_read_keeps_its_label() {
    assert_eq!(
        [
            EvidenceRead::Agent,
            EvidenceRead::SegmentedPoint,
            EvidenceRead::LegacyIntegrityPoint,
            EvidenceRead::LegacyScan,
        ]
        .map(evidence_read_name),
        [
            "agent_lookup",
            "segmented_point_lookup",
            "legacy_integrity_point_lookup",
            "legacy_scan",
        ]
    );
}

#[test]
fn only_an_active_read_reports_its_label_and_elapsed_time() {
    assert_eq!(partial_evidence_read(None), (None, None));
    assert_eq!(
        partial_evidence_read(Some((EvidenceRead::LegacyScan, 0))),
        (Some("legacy_scan"), Some(0))
    );
    assert_eq!(
        partial_evidence_read(Some((EvidenceRead::Agent, 1200))),
        (Some("agent_lookup"), Some(1200))
    );
}

#[test]
fn audit_driver_errors_abort_before_legacy_entries_can_be_classified() {
    assert_eq!(
        audit_legacy_scan(Err(AuditReadError::Driver)),
        Err("database")
    );
    assert_eq!(
        audit_legacy_scan(Err(AuditReadError::Unavailable)),
        Ok(LegacyScan::Unavailable)
    );
    assert_eq!(
        audit_legacy_scan(Err(AuditReadError::Invalid)),
        Ok(LegacyScan::Invalid)
    );
    assert_eq!(audit_legacy_scan(Ok(())), Ok(LegacyScan::Complete));
}

#[test]
fn audit_legacy_priority_preserves_unavailable_invalid_and_duplicate_results() {
    assert_eq!(
        audit_legacy_evidence::<u64>(None, LegacyScan::Unavailable, 3),
        LegacyEvidence::Classify("evidence_invalid")
    );
    assert_eq!(
        audit_legacy_evidence(Some(19), LegacyScan::Unavailable, 3),
        LegacyEvidence::Classify("evidence_unavailable")
    );
    assert_eq!(
        audit_legacy_evidence(Some(19), LegacyScan::Invalid, 3),
        LegacyEvidence::Classify("evidence_invalid")
    );
    assert_eq!(
        audit_legacy_evidence(Some(19), LegacyScan::Complete, 2),
        LegacyEvidence::Classify("duplicate_terminal")
    );
    assert_eq!(
        audit_legacy_evidence(Some(19), LegacyScan::Complete, 1),
        LegacyEvidence::Verify(19)
    );
}

#[test]
fn undispatched_failure_needs_a_persisted_receipt() {
    assert_eq!(
        audit_undispatched(AuditStatus::Failed, true),
        "receipt_terminal"
    );
    assert_eq!(
        audit_undispatched(AuditStatus::Failed, false),
        "status_mismatch"
    );
    for status in [AuditStatus::Queued, AuditStatus::WaitingAction] {
        assert_eq!(audit_undispatched(status, false), "unfinished");
        assert_eq!(audit_undispatched(status, true), "unfinished");
    }
    assert_eq!(
        audit_undispatched(AuditStatus::Cancelled, false),
        "receipt_terminal"
    );
    assert_eq!(
        audit_undispatched(AuditStatus::Completed, true),
        "status_mismatch"
    );
    assert_eq!(
        audit_undispatched(AuditStatus::InProgress, true),
        "status_mismatch"
    );
}

#[test]
fn deferred_evidence_uses_its_own_classification() {
    assert_eq!(audit_deferred(true), Some("evidence_deferred"));
    assert_eq!(audit_deferred(false), None);
}

#[test]
fn verified_status_must_match_the_durable_status() {
    for status in [
        AuditStatus::Completed,
        AuditStatus::Failed,
        AuditStatus::Cancelled,
    ] {
        assert_eq!(
            audit_verified_status(status, Some(status)),
            "verified_terminal"
        );
    }
    assert_eq!(
        audit_verified_status(AuditStatus::Completed, Some(AuditStatus::Failed)),
        "status_mismatch"
    );
    assert_eq!(
        audit_verified_status(AuditStatus::Completed, None),
        "evidence_invalid"
    );
    assert_eq!(
        audit_verified_status(AuditStatus::InProgress, Some(AuditStatus::InProgress)),
        "unfinished"
    );
}

#[test]
fn a_stored_error_keeps_its_kind() {
    assert_eq!(
        audit_evidence_failure(StoredAuditFailure::Driver),
        AuditReadError::Driver
    );
    assert_eq!(
        audit_evidence_failure(StoredAuditFailure::Unavailable),
        AuditReadError::Unavailable
    );
    assert_eq!(
        audit_evidence_failure(StoredAuditFailure::OtherDomain),
        AuditReadError::Invalid
    );
}

#[tokio::test]
async fn stored_evidence_is_read_through_the_lent_logs() {
    use super::{
        agent_log_conversation::{conversing, in_segments, row},
        agent_log_legacy_proof::LentStore,
        played_server::{page, refused},
    };
    use cma_core_store::task_audit::{AuditEvidencePort, StoredEvidence};

    let (store, server) = LentStore::played(false).await;
    let evidence = StoredEvidence(store.logs());
    let agent = conversing(4);
    assert_eq!(evidence.decode_agent(&row(4)).unwrap(), agent);
    let mut session = store.session().await;

    // An Agent without segments has no certified source, and a changed Agent has none to trust.
    let source = evidence.read_source(&agent, &row(4), &mut session).await;
    assert!(matches!(source, Ok(None)));
    let source = evidence.read_source(&agent, &row(5), &mut session).await;
    assert!(matches!(source, Err(AuditReadError::Invalid)));

    let scan = async |answer, session: &mut _| {
        server.lock().unwrap().find("agents", answer);
        let scan = evidence.scan_legacy(&agent, session, |_| Ok(())).await;
        server.lock().unwrap().finds.clear();
        scan
    };
    let driver = scan(refused(), &mut session).await;
    assert_eq!(driver, Err(AuditReadError::Driver));
    let segmented = scan(page(vec![in_segments(row(4))]), &mut session).await;
    assert_eq!(segmented, Err(AuditReadError::Unavailable));
}

#[test]
fn evidence_errors_preserve_driver_and_domain_classification() {
    assert_eq!(audit_read_failure(AuditReadError::Driver), Err("database"));
    assert_eq!(
        audit_read_failure(AuditReadError::Unavailable),
        Ok("evidence_unavailable")
    );
    assert_eq!(
        audit_read_failure(AuditReadError::Invalid),
        Ok("evidence_invalid")
    );
}

#[test]
fn missing_and_malformed_agents_have_distinct_results() {
    assert_eq!(audit_agent::<u64, u64>(None), Err("evidence_missing"));
    assert_eq!(
        audit_agent::<u64, u64>(Some(Err(19))),
        Err("evidence_invalid")
    );
    assert_eq!(audit_agent::<u64, u64>(Some(Ok(27))), Ok(27));
}

#[test]
fn terminal_multiplicity_requires_the_exact_turn() {
    assert!(!audit_terminal_count(11, None));
    assert!(!audit_terminal_count(11, Some(12)));
    assert!(audit_terminal_count(11, Some(11)));
}

#[test]
fn all_three_log_terminal_kinds_supply_their_turn() {
    assert_eq!(audit_terminal_turn(LogEvent::TurnCompleted(23)), Some(23));
    assert_eq!(audit_terminal_turn(LogEvent::TurnInterrupted(29)), Some(29));
    assert_eq!(audit_terminal_turn(LogEvent::TurnFailed(42)), Some(42));
    for event in [
        LogEvent::TurnStarted(7),
        LogEvent::Stopped,
        LogEvent::Deleted,
        LogEvent::Other,
    ] {
        assert_eq!(audit_terminal_turn(event), None);
    }
}

#[test]
fn only_an_absent_dispatch_defaults_the_turn_to_zero() {
    assert_eq!(audit_dispatch_turn(None), 0);
    assert_eq!(audit_dispatch_turn(Some(23)), 23);
    assert_eq!(audit_dispatch_turn(Some(u64::MAX)), u64::MAX);
}

#[test]
fn agent_evidence_query_preserves_exact_key_and_budget() {
    let query = audit_agent_query("agt-fixture");
    assert_eq!(
        (query.field, query.id, query.max_ms),
        ("_id", "agt-fixture", 1000)
    );
}

#[test]
fn only_a_missing_certified_source_selects_the_legacy_scan() {
    assert_eq!(
        audit_evidence_source(Ok(Some(41))),
        Ok(AuditEvidenceSource::Certified(41))
    );
    assert_eq!(
        audit_evidence_source::<u64>(Ok(None)),
        Ok(AuditEvidenceSource::Legacy)
    );
    assert_eq!(
        audit_evidence_source::<u64>(Err(AuditReadError::Driver)),
        Err("database")
    );
    assert_eq!(
        audit_evidence_source::<u64>(Err(AuditReadError::Invalid)),
        Ok(AuditEvidenceSource::ClassifyAll("evidence_invalid"))
    );
    assert_eq!(
        audit_evidence_source::<u64>(Err(AuditReadError::Unavailable)),
        Ok(AuditEvidenceSource::ClassifyAll("evidence_unavailable"))
    );
}

#[test]
fn audit_cohort_query_keeps_bounds_fields_and_one_row_overread() {
    let page = audit_cohort_page("2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z");
    assert_eq!(page.index, "agent_command_admission_cohort");
    assert_eq!(
        (page.lower_op, page.lower),
        ("$gte", "2026-01-01T00:00:00Z")
    );
    assert_eq!((page.upper_op, page.upper), ("$lt", "2026-01-02T00:00:00Z"));
    assert_eq!(
        (page.admitted_field, page.tie_breaker, page.sort_order),
        ("record.receipt.admitted_at", "_id", 1)
    );
    assert_eq!(
        (page.command_field, page.command_type),
        ("record.receipt.envelope.command.type", "message")
    );
    assert_eq!(
        (page.limit, page.batch_size, page.max_ms),
        (10_001, 50, 1000)
    );
    assert!(audit_cohort_count(10_000));
    assert!(!audit_cohort_count(10_001));
}

#[test]
fn audit_cohort_budgets_include_both_exact_limits() {
    let almost_full = CohortBudget {
        rows: 9_999,
        bytes: 16_777_215,
    };
    assert_eq!(
        audit_cohort_charge(almost_full, 1),
        Some(CohortBudget {
            rows: 10_000,
            bytes: 16_777_216
        })
    );
    assert_eq!(audit_cohort_charge(almost_full, 2), None);
    let full = CohortBudget {
        rows: 10_000,
        bytes: 16_777_216,
    };
    assert_eq!(audit_cohort_charge(full, 0), None);
    assert_eq!(
        audit_cohort_charge(CohortBudget { rows: 0, bytes: 8 }, usize::MAX),
        None
    );
}

#[test]
fn audit_cohort_exhaustion_keeps_the_exact_snapshot_count() {
    assert!(audit_cohort_exhausted(0, 0));
    assert!(audit_cohort_exhausted(9, 9));
    assert!(!audit_cohort_exhausted(9, 8));
    assert!(!audit_cohort_exhausted(9, 10));
}

#[test]
fn audit_cohort_timestamp_includes_start_but_excludes_end() {
    assert!(!audit_cohort_timestamp(10, 20, Some(9)));
    assert!(audit_cohort_timestamp(10, 20, Some(10)));
    assert!(audit_cohort_timestamp(10, 20, Some(19)));
    assert!(!audit_cohort_timestamp(10, 20, Some(20)));
    assert!(!audit_cohort_timestamp(10, 20, None));
}

#[test]
fn audit_cohort_rejects_empty_missing_and_duplicate_rows() {
    assert_eq!(audit_cohort_row_id(None), None);
    assert_eq!(audit_cohort_row_id(Some("")), None);
    assert_eq!(audit_cohort_row_id(Some("é")), Some("é"));
    assert_eq!(audit_cohort_row_unique(true), Ok(()));
    assert_eq!(audit_cohort_row_unique(false), Err("invalid_snapshot"));
}

#[test]
fn audit_cohort_duplicate_admission_precedes_either_command_path() {
    assert_eq!(
        audit_cohort_command(false, false),
        CohortCommand::Report("duplicate_admission")
    );
    assert_eq!(
        audit_cohort_command(false, true),
        CohortCommand::Report("duplicate_admission")
    );
    assert_eq!(
        audit_cohort_command(true, false),
        CohortCommand::Undispatched
    );
    assert_eq!(audit_cohort_command(true, true), CohortCommand::Observe);
}

use cma_core_store::task_audit::{write_audit_artifact, AuditArtifactPort, Entry, Report};
use std::{path::Path, sync::Mutex, time::Duration};

#[test]
fn private_audit_command_keeps_connection_and_total_limits() {
    let limits = audit_cli_limits();
    assert_eq!(
        (
            limits.deadline_seconds,
            limits.server_selection_seconds,
            limits.connect_seconds
        ),
        (20, 3, 3)
    );
}

#[derive(Default)]
struct ArtifactPort {
    invalid_input: bool,
    stall_observation: bool,
    calls: Mutex<Vec<&'static str>>,
    payload: Mutex<Vec<u8>>,
}

impl AuditArtifactPort for ArtifactPort {
    fn read(&self, _: &Path) -> Result<Vec<u8>, &'static str> {
        self.calls.lock().unwrap().push("read");
        if self.invalid_input {
            return Ok(b"[".to_vec());
        }
        Ok(br#"{"from":"2026-01-01T00:00:00Z","to":null,"overdue_seconds":60}"#.to_vec())
    }

    fn require_parent(&self, _: &Path) -> Result<(), &'static str> {
        self.calls.lock().unwrap().push("validate output");
        Ok(())
    }

    fn publish(&self, _: &Path, payload: &[u8]) -> Result<(), &'static str> {
        self.calls.lock().unwrap().push("publish");
        *self.payload.lock().unwrap() = payload.to_vec();
        Ok(())
    }

    async fn observe(
        &self,
        selection: &Selection,
        selection_timeout: Duration,
        connect_timeout: Duration,
    ) -> Result<Report, &'static str> {
        self.calls.lock().unwrap().push("observe");
        assert_eq!(
            (selection_timeout, connect_timeout),
            (Duration::from_secs(3), Duration::from_secs(3))
        );
        assert_eq!(selection.from, "2026-01-01T00:00:00Z");
        if self.stall_observation {
            return std::future::pending().await;
        }
        let mut report = Report::new(selection.clone(), 1, 2, 3, 1);
        report.push(Entry::invalid("opaque-command"));
        Ok(report)
    }
}

#[tokio::test]
async fn private_audit_decodes_then_observes_then_publishes() {
    let port = ArtifactPort::default();
    let report = write_audit_artifact(&port, Path::new("request"), Path::new("output"))
        .await
        .unwrap();
    assert_eq!((report.accepted, report.exceptions), (1, 1));
    assert_eq!(
        port.calls.into_inner().unwrap(),
        ["read", "validate output", "observe", "publish"]
    );
    let artifact: serde_json::Value =
        serde_json::from_slice(&port.payload.into_inner().unwrap()).unwrap();
    assert_eq!(artifact["writes"], false);
    assert_eq!(artifact["accepted"], 1);
    assert_eq!(artifact["exceptions"][0]["command_id"], "opaque-command");
}

#[tokio::test]
async fn private_audit_rejects_bad_input_before_connecting_or_publishing() {
    let port = ArtifactPort {
        invalid_input: true,
        ..ArtifactPort::default()
    };
    let result = write_audit_artifact(&port, Path::new("request"), Path::new("output")).await;
    assert!(matches!(result, Err("invalid_selection")));
    assert_eq!(port.calls.into_inner().unwrap(), ["read"]);
    assert!(port.payload.into_inner().unwrap().is_empty());
}

#[test]
fn private_audit_keeps_exact_codec_failure_labels() {
    assert_eq!(
        audit_cli_codec::<u64>(CliCodec::Request, None),
        Err("invalid_selection")
    );
    assert_eq!(
        audit_cli_codec::<u64>(CliCodec::Report, None),
        Err("invalid_snapshot")
    );
    assert_eq!(audit_cli_codec(CliCodec::Request, Some(7)), Ok(7));
}

#[tokio::test(start_paused = true)]
async fn private_audit_timeout_never_publishes_an_artifact() {
    let port = ArtifactPort {
        stall_observation: true,
        ..ArtifactPort::default()
    };
    let started = tokio::time::Instant::now();
    let result = write_audit_artifact(&port, Path::new("request"), Path::new("output")).await;
    assert!(matches!(result, Err("timeout")));
    assert_eq!(started.elapsed(), Duration::from_secs(20));
    assert_eq!(
        port.calls.into_inner().unwrap(),
        ["read", "validate output", "observe"]
    );
    assert!(port.payload.into_inner().unwrap().is_empty());
}

#[test]
fn snapshot_recheck_compares_subtype_and_every_byte() {
    use cma_core_store::task_audit::cohort_rules::{audit_snapshot_recheck, CollectionIdentity};

    let identity = CollectionIdentity {
        subtype: 4,
        bytes: &[21; 16],
    };
    let mut changed_tail = [21; 16];
    changed_tail[15] = 52;
    assert_eq!(audit_snapshot_recheck(41, identity, identity), Ok(41));
    for observation in [
        CollectionIdentity {
            subtype: 3,
            ..identity
        },
        CollectionIdentity {
            bytes: &changed_tail,
            ..identity
        },
        CollectionIdentity {
            bytes: &changed_tail[..15],
            ..identity
        },
    ] {
        assert_eq!(
            audit_snapshot_recheck(41, identity, observation),
            Err("invalid_snapshot")
        );
    }
}

#[test]
fn failed_snapshot_abort_overrides_the_sample_result() {
    use cma_core_store::task_audit::cohort_rules::audit_snapshot_abort;

    for sample in [Ok(41), Err("invalid_snapshot")] {
        assert_eq!(audit_snapshot_abort(sample, Ok::<(), u8>(())), sample);
        assert_eq!(audit_snapshot_abort(sample, Err(7u8)), Err("database"));
    }
}

#[test]
fn a_row_that_does_not_decode_stays_in_the_report() {
    assert_eq!(audit_cohort_row(Ok::<_, u8>(7)), CohortRow::Process(7));
    assert_eq!(audit_cohort_row(Err::<u64, _>(1u8)), CohortRow::Invalid);
}

#[test]
fn a_refused_observation_clears_the_evidence_for_good() {
    assert_eq!(audit_observed_evidence(Some(7), Ok::<_, u8>(())), Some(7));
    let cleared = audit_observed_evidence(Some(7), Err(1u8));
    assert_eq!(cleared, None);
    assert_eq!(audit_observed_evidence(cleared, Ok::<_, u8>(())), None);
}

#[test]
fn a_command_entry_keeps_its_status_and_age() {
    use super::command_row_authority::command;
    use layer2_core::sandbox::agent_io::AgentResponseStatus;

    let mut command = command();
    let admitted = layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at).unwrap();
    for (status, name) in [
        (AgentResponseStatus::Queued, "queued"),
        (AgentResponseStatus::InProgress, "in_progress"),
        (AgentResponseStatus::WaitingAction, "waiting_action"),
        (AgentResponseStatus::Completed, "completed"),
        (AgentResponseStatus::Failed, "failed"),
        (AgentResponseStatus::Cancelled, "cancelled"),
    ] {
        command.status = status;
        // A clock before admission reads as age zero.
        for (observed, age) in [(admitted + 65, 65), (admitted - 1, 0)] {
            let entry = Entry::from_command(&command, observed);
            assert_eq!(entry.command_id, "command-1");
            assert_eq!(entry.agent_id.as_deref(), Some("agt_fixture"));
            assert_eq!(
                entry.admitted_at.as_deref(),
                Some(command.receipt.admitted_at.as_str())
            );
            assert_eq!(entry.status, Some(name));
            assert_eq!(entry.age_seconds, Some(age));
            assert_eq!((entry.overdue, entry.result), (false, "unfinished"));
        }
    }
}

#[test]
fn a_selection_reads_only_canonical_bounds() {
    let from = layer2_core::seconds_from_rfc3339("2026-01-01T00:00:00Z").unwrap();
    let selection = |start: &str, end: Option<&str>| Selection {
        from: start.into(),
        to: end.map(Into::into),
        overdue_seconds: 60,
    };
    let start = "2026-01-01T00:00:00Z";
    let open = selection(start, None);
    assert_eq!(open.bounds(from - 1), Err("not_started"));
    assert_eq!(open.bounds(from), Ok((from, from)));
    let closed = selection(start, Some("2026-01-01T00:01:00Z"));
    assert_eq!(closed.bounds(from + 7), Ok((from, from + 7)));
    assert_eq!(closed.bounds(from + 700), Ok((from, from + 60)));
    for (start, end) in [
        ("2026-01-01T00:00:00+00:00", None),
        ("2026-01-01T00:00:00.000Z", None),
        ("not a time", None),
        (start, Some("2026-01-01T00:01:00.5Z")),
        (start, Some(start)),
    ] {
        assert_eq!(
            selection(start, end).bounds(from + 700),
            Err("invalid_selection"),
            "{start} {end:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_sample_ends_at_its_exact_deadline() {
    use cma_core_store::task_audit::sample;
    use tokio::time::{sleep, Instant};

    let started = Instant::now();
    let finished = sample(async |_| {
        sleep(Duration::from_millis(9_999)).await;
        Ok(19)
    })
    .await;
    assert_eq!(finished, Ok(19));
    assert_eq!(started.elapsed(), Duration::from_millis(9_999));

    assert_eq!(
        sample(async |_| Err::<u64, _>("driver")).await,
        Err("driver")
    );

    let started = Instant::now();
    let mut completed = false;
    let late = sample(async |_| {
        sleep(Duration::from_millis(10_001)).await;
        completed = true;
        Ok(19)
    })
    .await;
    assert_eq!(late, Err("timeout"));
    assert_eq!(started.elapsed(), Duration::from_secs(10));
    assert!(!completed);
}

// Audit one dispatched command against a legacy log with these rows and this end.
async fn audit_legacy_log(
    rows: Vec<(u64, layer2_core::sandbox::AgentLogKind)>,
    end: Result<(), AuditReadError>,
) -> Result<&'static str, &'static str> {
    use super::{command_row_authority::command, mongo_peer, retained_decisions::agent};
    use cma_core_store::{task_audit::AuditEvidencePort, CoreStore};
    use layer2_core::sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentResponseStatus, CommandClaim, CommandDispatch,
            CommandEvidence, CommandLease,
        },
        store::SandboxStoreError,
        Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery,
    };
    use mongodb::{
        bson::{doc, Document},
        ClientSession,
    };

    struct LegacyLog(Vec<(u64, AgentLogKind)>, Result<(), AuditReadError>);
    impl AuditEvidencePort for LegacyLog {
        type Source = ();

        fn decode_agent(&self, _: &Document) -> Result<Agent, SandboxStoreError> {
            Ok(agent())
        }
        async fn read_source(
            &self,
            _: &Agent,
            _: &Document,
            _: &mut ClientSession,
        ) -> Result<Option<()>, AuditReadError> {
            Ok(None)
        }
        async fn read_segmented(
            &self,
            _: &(),
            _: &[(usize, AdmittedAgentCommand)],
            _: &mut ClientSession,
        ) -> Result<Vec<Result<CommandEvidence, AuditReadError>>, AuditReadError> {
            unreachable!()
        }
        async fn scan_legacy(
            &self,
            agent: &Agent,
            _: &mut ClientSession,
            mut visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
        ) -> Result<(), AuditReadError> {
            for (seq, kind) in &self.0 {
                let row = AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq: *seq,
                    appended_at: "2026-01-01T00:00:01Z".into(),
                    kind: kind.clone(),
                };
                assert_eq!(visit(row), Ok(()));
            }
            self.1
        }
    }

    // The command was dispatched at sequence 5 for turn 6.
    let mut dispatched = command();
    let claim = CommandClaim {
        agent_id: agent().id,
        command_id: dispatched.receipt.envelope.command_id.clone(),
        holder: "fixture-holder".into(),
        fence: 1,
    };
    dispatched.status = AgentResponseStatus::InProgress;
    dispatched.work.lease = Some(CommandLease {
        claim: claim.clone(),
        expires_at: "2026-01-01T00:01:00Z".into(),
    });
    dispatched.work.dispatch = Some(CommandDispatch {
        claim,
        operation_sequence: 5,
        turn_sequence: 6,
        runtime_generation: 4,
        fenced_at: "2026-01-01T00:00:01Z".into(),
        delivery: AgentOperationDelivery::DispatchFenced,
    });
    let agent_row = mongo_peer::batch("agents", [doc! {"_id": "row"}]);
    let peer = mongo_peer::Peer::start([agent_row]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let mut entries = [Entry::from_command(&dispatched, 1_767_225_700)];
    let outcome = store
        .classify_audit_agent(
            &LegacyLog(rows, end),
            &agent().id,
            &[(0, dispatched)],
            &mut entries,
            &mut session,
        )
        .await;
    assert_eq!(peer.commands().len(), 1);
    outcome.map(|()| entries[0].result)
}

#[tokio::test]
async fn a_refused_log_row_drops_the_evidence_of_its_command() {
    use layer2_core::sandbox::AgentLogKind;

    let rows = |sequences: &[u64]| {
        let row = |seq: &u64| (*seq, AgentLogKind::Deleted);
        sequences.iter().map(row).collect::<Vec<_>>()
    };
    let unavailable = Err(AuditReadError::Unavailable);
    for (sequences, end, expected) in [
        // Accepted rows keep the evidence, so the interrupted scan decides.
        (&[1, 2][..], unavailable, Ok("evidence_unavailable")),
        // A gap refuses row 3. The good rows after it do not bring the evidence back.
        (&[1, 3, 2, 3], unavailable, Ok("evidence_invalid")),
        (
            &[1, 2],
            Err(AuditReadError::Invalid),
            Ok("evidence_invalid"),
        ),
        (&[1, 2], Err(AuditReadError::Driver), Err("database")),
    ] {
        assert_eq!(audit_legacy_log(rows(sequences), end).await, expected);
    }
}

#[tokio::test]
async fn an_audit_rechecks_its_index_and_ends_its_snapshot() {
    use super::{
        command_row_authority::command,
        mongo_peer::{batch, Peer},
    };
    use cma_core_store::{
        agent_commands::records,
        task_audit::{AuditEvidencePort, AuditSnapshotPort, SampleTiming},
        CoreStore,
    };
    use layer2_core::sandbox::{
        agent_io::{AdmittedAgentCommand, CommandEvidence},
        store::SandboxStoreError,
        Agent, AgentLogEntry,
    };
    use mongodb::{
        bson::{doc, spec::BinarySubtype, Binary, Document},
        ClientSession, Database,
    };

    // No command of this cohort was dispatched, so no evidence is read.
    struct NoEvidence;
    impl AuditEvidencePort for NoEvidence {
        type Source = ();

        fn decode_agent(&self, _: &Document) -> Result<Agent, SandboxStoreError> {
            unreachable!()
        }
        async fn read_source(
            &self,
            _: &Agent,
            _: &Document,
            _: &mut ClientSession,
        ) -> Result<Option<()>, AuditReadError> {
            unreachable!()
        }
        async fn read_segmented(
            &self,
            _: &(),
            _: &[(usize, AdmittedAgentCommand)],
            _: &mut ClientSession,
        ) -> Result<Vec<Result<CommandEvidence, AuditReadError>>, AuditReadError> {
            unreachable!()
        }
        async fn scan_legacy(
            &self,
            _: &Agent,
            _: &mut ClientSession,
            _: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
        ) -> Result<(), AuditReadError> {
            unreachable!()
        }
    }
    struct Port(Mutex<Vec<Binary>>);
    impl AuditSnapshotPort for Port {
        async fn command_cohort_identity(
            &self,
            database: &Database,
        ) -> Result<Binary, &'static str> {
            assert_eq!(database.name(), "peer");
            self.0.lock().unwrap().pop().ok_or("no identity is planned")
        }
    }

    let identity = |byte: u8| Binary {
        subtype: BinarySubtype::Uuid,
        bytes: vec![byte; 16],
    };
    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: Some("2026-01-01T01:00:00Z".into()),
        overdue_seconds: 60,
    };
    let observed = layer2_core::seconds_from_rfc3339("2026-01-01T00:10:00Z").unwrap();
    let row = records::document(&command()).unwrap();
    let count = batch("agent_commands", [doc! {"_id": 1_i32, "n": 1_i32}]);
    let rows = batch("agent_commands", [row]);
    let refusal = doc! {"ok": 0, "code": 8241_i32, "errmsg": "fixture refusal"};
    let ended = doc! {"ok": 1};
    for (current, replies, result, names) in [
        (
            Some(identity(7)),
            vec![count.clone(), rows.clone(), ended.clone()],
            Ok(()),
            &["aggregate", "find", "abortTransaction"][..],
        ),
        (
            Some(identity(8)),
            vec![count.clone(), rows.clone(), ended.clone()],
            Err("invalid_snapshot"),
            &["aggregate", "find", "abortTransaction"],
        ),
        (
            None,
            vec![count.clone(), rows.clone(), ended.clone()],
            Err("database"),
            &["aggregate", "find", "abortTransaction"],
        ),
        (
            Some(identity(7)),
            vec![refusal, ended.clone()],
            Err("database"),
            &["aggregate", "abortTransaction"],
        ),
    ] {
        let peer = Peer::start(replies).await;
        let store = CoreStore::new(peer.client.database("peer"));
        let port = Port(Mutex::new(current.into_iter().collect()));
        let report = store
            .observe_audit_snapshot(
                &NoEvidence,
                &port,
                &selection,
                observed,
                &identity(7),
                &mut SampleTiming::new(),
            )
            .await;
        if let Ok(report) = &report {
            assert_eq!((report.accepted, report.overdue), (1, 1));
            assert_eq!(report.classes.get("unfinished"), Some(&1));
        }
        assert_eq!(report.map(|_| ()), result);
        let commands = peer.commands();
        let actual = commands
            .iter()
            .map(|command| command.keys().next().unwrap().as_str())
            .collect::<Vec<_>>();
        assert_eq!(actual, names);
        // Every command belongs to the one transaction that the first read opened.
        assert_eq!(
            commands[0].get_document("readConcern").unwrap(),
            &doc! {"level": "snapshot"}
        );
        assert!(commands[0].get_bool("startTransaction").unwrap());
        for command in &commands {
            for field in ["lsid", "txnNumber"] {
                assert_eq!(command.get(field).unwrap(), commands[0].get(field).unwrap());
            }
        }
    }

    // The outer sample reads the opening identity itself, before the same snapshot.
    let peer = Peer::start([count, rows, ended]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let port = Port(Mutex::new(vec![identity(7), identity(7)]));
    let report = store
        .observe_task_audit(&NoEvidence, &port, &selection)
        .await
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert!(port.0.lock().unwrap().is_empty());
    assert_eq!(peer.commands().len(), 3);
    let absent = store
        .observe_task_audit(&NoEvidence, &Port(Mutex::new(vec![])), &selection)
        .await;
    assert_eq!(absent.err(), Some("database"));
    assert!(peer.commands().is_empty());
}

#[test]
fn each_response_status_keeps_its_audit_status() {
    use layer2_core::sandbox::agent_io::AgentResponseStatus;

    for (stored, expected) in [
        (AgentResponseStatus::Queued, AuditStatus::Queued),
        (AgentResponseStatus::InProgress, AuditStatus::InProgress),
        (
            AgentResponseStatus::WaitingAction,
            AuditStatus::WaitingAction,
        ),
        (AgentResponseStatus::Completed, AuditStatus::Completed),
        (AgentResponseStatus::Failed, AuditStatus::Failed),
        (AgentResponseStatus::Cancelled, AuditStatus::Cancelled),
    ] {
        assert_eq!(audit_response_status(stored), expected);
    }
}

#[tokio::test]
async fn every_turn_ending_counts_for_the_dispatched_turn_only() {
    use layer2_core::sandbox::{AgentLogKind, TypedFailure};

    let completed = |turn_sequence| AgentLogKind::TurnCompleted { turn_sequence };
    let interrupted = |turn_sequence| AgentLogKind::TurnInterrupted { turn_sequence };
    let failed = |turn_sequence| AgentLogKind::TurnFailed {
        turn_sequence,
        failure: TypedFailure {
            class: "fixture".into(),
            detail: "fixture".into(),
        },
    };
    // The command was dispatched for turn 6. A second ending of that turn is a duplicate.
    for second in [completed(6), interrupted(6), failed(6)] {
        let rows = vec![(1, completed(6)), (2, second)];
        assert_eq!(
            audit_legacy_log(rows, Ok(())).await,
            Ok("duplicate_terminal")
        );
    }
    for second in [
        completed(7),
        interrupted(7),
        failed(7),
        AgentLogKind::Deleted,
    ] {
        let rows = vec![(1, completed(6)), (2, second)];
        assert_ne!(
            audit_legacy_log(rows, Ok(())).await,
            Ok("duplicate_terminal")
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_sample_measures_one_read_after_the_other() {
    use cma_core_store::task_audit::{measure_evidence_read, rules::EvidenceRead, sample};
    use tokio::time::sleep;

    let read = |value: u64| {
        measure_evidence_read(EvidenceRead::LegacyScan, async move {
            sleep(Duration::from_millis(3)).await;
            value
        })
    };
    // Outside a sample a read is not measured, so it may contain another one.
    assert_eq!(
        measure_evidence_read(EvidenceRead::LegacyScan, read(7)).await,
        7
    );
    let serial = sample(async |_| Ok((read(7).await, read(8).await))).await;
    assert_eq!(serial, Ok((7, 8)));

    // Inside a sample a second read cannot start before the first one ends.
    #[cfg(debug_assertions)]
    {
        let nested = tokio::spawn(async move {
            sample(async |_| Ok(measure_evidence_read(EvidenceRead::LegacyScan, read(7)).await))
                .await
        });
        assert!(nested.await.unwrap_err().is_panic());
    }
}
