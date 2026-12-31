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
    assert_eq!(audit_terminal_turn(AuditLogEvent::Completed(23)), Some(23));
    assert_eq!(
        audit_terminal_turn(AuditLogEvent::Interrupted(29)),
        Some(29)
    );
    assert_eq!(audit_terminal_turn(AuditLogEvent::Failed(42)), Some(42));
    assert_eq!(audit_terminal_turn(AuditLogEvent::Other), None);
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
