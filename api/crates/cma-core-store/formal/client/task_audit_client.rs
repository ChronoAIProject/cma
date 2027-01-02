use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::task_audit::{cli_rules::*, cohort_rules::*, evidence_rules::*, rules::*};
use vstd::prelude::*;

verus! {
    fn selection_input(bytes: usize) {
        let final_byte = audit_selection_input(512);
        assert(final_byte);
        let excess = audit_selection_input(513);
        assert(!excess); // checks audit_selection_input_rule with task_audit_client::selection_input in task_audit::configuration_cap_counts_utf8_bytes
        let actual = audit_selection_input(bytes);
        assert(actual == (bytes <= 512));
    }

    fn timestamp(seconds: u64, supplied: &str, rendered: &str) {
        proof! { reveal_strlit("same-local"); reveal_strlit("same-utc"); }
        let mismatch = audit_timestamp(17, "same-local", "same-utc");
        assert(mismatch.is_none()); // checks audit_timestamp_rule with task_audit_client::timestamp in task_audit::parsed_timestamp_requires_an_exact_utc_round_trip
        let exact = audit_timestamp(17, "same-utc", "same-utc");
        assert(exact == Some(17u64));
        let actual = audit_timestamp(seconds, supplied, rendered);
        assert(actual.is_some() ==> actual.unwrap() == seconds && supplied@ == rendered@);
        assert(actual.is_none() ==> supplied@ != rendered@);
    }

    fn bounds(from: u64, to: Option<u64>, overdue: u64, observed: u64) {
        let invalid = audit_bounds(10, Some(10u64), 60, 9);
        assert(invalid == AuditBounds::Invalid); // checks audit_bounds_rule with task_audit_client::bounds in task_audit::cohort_rejects_invalid_ranges_before_observation
        let future = audit_bounds(10, None, 60, 9);
        assert(future == AuditBounds::NotStarted);
        let inclusive = audit_bounds(10, None, 604_800, 10);
        assert(inclusive == (AuditBounds::Read { from: 10, through: 10 }));
        let capped = audit_bounds(10, Some(20u64), 60, 30);
        assert(capped == (AuditBounds::Read { from: 10, through: 20 }));
        let actual = audit_bounds(from, to, overdue, observed);
        assert(match actual {
            AuditBounds::Invalid => (to.is_some() && to.unwrap() <= from) || overdue < 60 || overdue > 604_800,
            AuditBounds::NotStarted => observed < from,
            AuditBounds::Read { from: lower, through } => lower == from && from <= through && through <= observed,
        });
    }

    fn report_class(result: &str) {
        proof! { reveal_strlit("receipt_terminal"); reveal_strlit("verified_terminal"); reveal_strlit("unfinished"); reveal_strlit("invalid_record"); }
        let receipt = audit_report_class("receipt_terminal");
        assert(receipt == AuditReportClass::Terminal); // checks audit_report_class_rule with task_audit_client::report_class in task_audit::only_verified_and_receipt_results_are_terminal
        let verified = audit_report_class("verified_terminal");
        assert(verified == AuditReportClass::Terminal);
        let unfinished = audit_report_class("unfinished");
        assert(unfinished == AuditReportClass::Unfinished);
        let invalid = audit_report_class("invalid_record");
        assert(invalid == AuditReportClass::Exception);
        let actual = audit_report_class(result);
        assert((actual == AuditReportClass::Terminal)
            == (result@ == "verified_terminal"@ || result@ == "receipt_terminal"@));
    }

    fn report_entry(class: AuditReportClass, overdue: bool, age: Option<u64>, oldest: u64) {
        let terminal = audit_report_entry(AuditReportClass::Terminal, false, Some(60u64), 12);
        assert(terminal.oldest_unfinished_age == 12); // checks audit_report_entry_rule with task_audit_client::report_entry in task_audit::report_selects_exceptions_and_ignores_terminal_ages
        assert(!terminal.exception);
        let remained = audit_report_entry(AuditReportClass::Unfinished, true, None, 12);
        assert(remained.exception && remained.oldest_unfinished_age == 12);
        let exceptional = audit_report_entry(AuditReportClass::Exception, false, Some(50u64), 12);
        assert(exceptional.exception && exceptional.oldest_unfinished_age == 50);
        let actual = audit_report_entry(class, overdue, age, oldest);
        assert(actual.exception == (overdue || class == AuditReportClass::Exception));
        assert(actual.oldest_unfinished_age >= oldest);
    }

    fn counter_next(current: u64, increment: bool) {
        let full = audit_counter_next(u64::MAX, true);
        assert(full.is_none()); // checks audit_counter_next_rule with task_audit_client::counter_next in task_audit::report_increments_each_present_bucket_and_preserves_the_counter_limit
        let last = audit_counter_next(u64::MAX - 1, true);
        assert(last == Some(u64::MAX));
        let unchanged = audit_counter_next(u64::MAX, false);
        assert(unchanged == Some(u64::MAX));
        let actual = audit_counter_next(current, increment);
        let ghost total = current as int + if increment { 1int } else { 0int };
        assert(total <= u64::MAX ==> actual.is_some() && actual.unwrap() as int == total);
        assert(total > u64::MAX ==> actual.is_none());
    }

    fn observed_age(admitted: u64, observed: u64) {
        let future = audit_observed_age(11, 10);
        assert(future == 0); // checks audit_observed_age_rule with task_audit_client::observed_age in task_audit::report_age_starts_at_the_admission_clock
        let elapsed = audit_observed_age(10, 17);
        assert(elapsed == 7);
        let actual = audit_observed_age(admitted, observed);
        assert(observed <= admitted ==> actual == 0);
        assert(observed > admitted ==> actual > 0 && actual as int + admitted as int == observed as int);
    }

    fn overdue(result: &str, age: Option<u64>, threshold: u64) {
        proof! { reveal_strlit("unfinished"); reveal_strlit("invalid_record"); reveal_strlit("verified_terminal"); reveal_strlit("receipt_terminal"); }
        let exact = audit_overdue("unfinished", Some(60u64), 60);
        assert(exact); // checks audit_overdue_rule with task_audit_client::overdue in task_audit::only_known_nonterminal_ages_at_the_threshold_are_overdue
        let early = audit_overdue("unfinished", Some(59u64), 60);
        assert(!early);
        let invalid = audit_overdue("invalid_record", Some(60u64), 60);
        assert(invalid);
        let unknown = audit_overdue("unfinished", None, 0);
        assert(!unknown);
        let terminal = audit_overdue("verified_terminal", Some(90u64), 60);
        assert(!terminal);
        let receipt = audit_overdue("receipt_terminal", Some(90u64), 60);
        assert(!receipt);
        let actual = audit_overdue(result, age, threshold);
        let ghost live = result@ != "verified_terminal"@ && result@ != "receipt_terminal"@;
        assert(actual == (live && match age {
            Some(seconds) => seconds >= threshold,
            None => false,
        }));
    }

    fn metrics_incomplete(result: &str, count: u64) {
        proof! { reveal_strlit("invalid_record"); reveal_strlit("unfinished"); reveal_strlit("verified_terminal"); reveal_strlit("receipt_terminal"); }
        let vacant = audit_metrics_incomplete("invalid_record", 0);
        assert(!vacant); // checks audit_metrics_incomplete_rule with task_audit_client::metrics_incomplete in task_audit::only_nonzero_exceptional_classes_mark_metrics_incomplete
        let invalid = audit_metrics_incomplete("invalid_record", 1);
        assert(invalid);
        let accepted = audit_metrics_incomplete("receipt_terminal", 1);
        assert(!accepted);
        let actual = audit_metrics_incomplete(result, count);
        assert(actual ==> count > 0);
        assert(actual ==> result@ != "unfinished"@ && result@ != "verified_terminal"@ && result@ != "receipt_terminal"@);
    }

    fn sample_deadline() {
        let seconds = audit_sample_deadline();
        assert(seconds == 10); // checks audit_sample_deadline_rule with task_audit_client::sample_deadline in task_audit::audit_sampling_keeps_the_ten_second_timeout_budget
    }

    fn completion<T>(observed: Option<Result<T, &'static str>>) {
        let late = audit_sample_outcome::<u64>(None);
        assert(late.outcome@ == "timeout"@); // checks audit_sample_outcome_rule with task_audit_client::completion in task_audit::audit_sampling_keeps_payload_and_maps_the_deadline_to_timeout
        assert(late.result == Err("timeout"));
        let success = audit_sample_outcome(Some(Ok(19u64)));
        assert(success.outcome@ == "success"@ && success.result == Ok(19u64));
        let refused = audit_sample_outcome::<u64>(Some(Err("driver")));
        assert(refused.outcome@ == "driver"@ && refused.result == Err("driver"));
        let actual = audit_sample_outcome(observed);
        assert(observed.is_some() ==> actual.result == observed.unwrap());
        assert(observed.is_none() ==> actual.outcome@ == "timeout"@ && actual.result == Err("timeout"));
    }
    fn audit_scan(raw: Result<(), AuditReadError>) {
        let driver = audit_legacy_scan(Err(AuditReadError::Driver));
        let unavailable = audit_legacy_scan(Err(AuditReadError::Unavailable));
        let invalid = audit_legacy_scan(Err(AuditReadError::Invalid));
        let success = audit_legacy_scan(Ok(()));
        assert(driver matches Err(label) && label@ == "database"@); // checks audit_legacy_scan_rule with task_audit_client::audit_scan in task_audit::audit_driver_errors_abort_before_legacy_entries_can_be_classified
        assert(unavailable == Ok(LegacyScan::Unavailable));
        assert(invalid == Ok(LegacyScan::Invalid));
        assert(success == Ok(LegacyScan::Complete));
        let observed = audit_legacy_scan(raw);
        assert(observed.is_err() == (raw == Err(AuditReadError::Driver)));
    }

    fn evidence_priority(evidence: Option<u64>, scan: LegacyScan, terminals: u64) {
        proof! {
            reveal_strlit("evidence_invalid");
            reveal_strlit("evidence_unavailable");
            reveal_strlit("duplicate_terminal");
        }
        let missing = audit_legacy_evidence::<u64>(None, LegacyScan::Unavailable, 3);
        let unavailable = audit_legacy_evidence(Some(19u64), LegacyScan::Unavailable, 3);
        let duplicate = audit_legacy_evidence(Some(19u64), LegacyScan::Complete, 2);
        let last_single = audit_legacy_evidence(Some(19u64), LegacyScan::Complete, 1);
        assert(duplicate matches LegacyEvidence::Classify(label) && label@ == "duplicate_terminal"@); // checks audit_legacy_evidence_rule with task_audit_client::evidence_priority in task_audit::audit_legacy_priority_preserves_unavailable_invalid_and_duplicate_results
        assert(missing matches LegacyEvidence::Classify(label) && label@ == "evidence_invalid"@);
        assert(unavailable matches LegacyEvidence::Classify(label) && label@ == "evidence_unavailable"@);
        assert(last_single == LegacyEvidence::Verify(19u64));
        let actual = audit_legacy_evidence(evidence, scan, terminals);
        assert((actual matches LegacyEvidence::Verify(value) && evidence == Some(value))
            == (evidence.is_some() && scan == LegacyScan::Complete && terminals <= 1));
    }

    fn undispatched_status(status: AuditStatus, failure: bool) {
        let receipt = audit_undispatched(AuditStatus::Failed, true);
        assert(receipt@ == "receipt_terminal"@); // checks audit_undispatched_rule with task_audit_client::undispatched_status in task_audit::undispatched_failure_needs_a_persisted_receipt
        let undocumented = audit_undispatched(AuditStatus::Failed, false);
        assert(undocumented@ == "status_mismatch"@);
        let actual = audit_undispatched(status, failure);
        let ghost unfinished = status == AuditStatus::Queued || status == AuditStatus::WaitingAction;
        let ghost terminal = status == AuditStatus::Cancelled || (status == AuditStatus::Failed && failure);
        assert(unfinished ==> actual@ == "unfinished"@);
        assert(terminal ==> actual@ == "receipt_terminal"@);
        assert(!unfinished && !terminal ==> actual@ == "status_mismatch"@);
    }

    fn deferred_evidence(value: bool) {
        let deferred = audit_deferred(true);
        assert(deferred matches Some(label) && label@ == "evidence_deferred"@); // checks audit_deferred_rule with task_audit_client::deferred_evidence in task_audit::deferred_evidence_uses_its_own_classification
        let observed = audit_deferred(value);
        assert(match observed {
            None => !value,
            Some(label) => value && label@ == "evidence_deferred"@,
        });
    }

    fn verified_status(durable: AuditStatus, observed: Option<AuditStatus>) {
        let changed = audit_verified_status(AuditStatus::Completed, Some(AuditStatus::Failed));
        assert(changed@ == "status_mismatch"@); // checks audit_verified_status_rule with task_audit_client::verified_status in task_audit::verified_status_must_match_the_durable_status
        let present = audit_verified_status(AuditStatus::Failed, Some(AuditStatus::Failed));
        assert(present@ == "verified_terminal"@);
        let missing = audit_verified_status(AuditStatus::Failed, None);
        assert(missing@ == "evidence_invalid"@);
        let actual = audit_verified_status(durable, observed);
        assert(match observed {
            None => actual@ == "evidence_invalid"@,
            Some(value) if value != durable => actual@ == "status_mismatch"@,
            Some(AuditStatus::Completed | AuditStatus::Failed | AuditStatus::Cancelled) => actual@ == "verified_terminal"@,
            Some(_) => actual@ == "unfinished"@,
        });
    }

    fn read_failure(error: AuditReadError) {
        let failure = audit_read_failure(AuditReadError::Unavailable);
        assert(failure matches Ok(label) && label@ == "evidence_unavailable"@); // checks audit_read_failure_rule with task_audit_client::read_failure in task_audit::evidence_errors_preserve_driver_and_domain_classification
        let actual = audit_read_failure(error);
        assert(match error {
            AuditReadError::Driver => actual matches Err(label) && label@ == "database"@,
            AuditReadError::Unavailable => actual matches Ok(label) && label@ == "evidence_unavailable"@,
            AuditReadError::Invalid => actual matches Ok(label) && label@ == "evidence_invalid"@,
        });
    }

    fn agent_evidence(observed: Option<Result<u64, u64>>) {
        let missing = audit_agent::<u64, u64>(None);
        assert(missing matches Err(label) && label@ == "evidence_missing"@); // checks audit_agent_rule with task_audit_client::agent_evidence in task_audit::missing_and_malformed_agents_have_distinct_results
        let invalid = audit_agent::<u64, u64>(Some(Err(11)));
        assert(invalid matches Err(label) && label@ == "evidence_invalid"@);
        let actual = audit_agent(observed);
        assert(match observed {
            None => actual matches Err(label) && label@ == "evidence_missing"@,
            Some(Err(_)) => actual matches Err(label) && label@ == "evidence_invalid"@,
            Some(Ok(value)) => actual == Ok(value),
        });
    }

    fn terminal_count(expected: u64, observed: Option<u64>) {
        let other = audit_terminal_count(11, Some(12u64));
        assert(!other); // checks audit_terminal_count_rule with task_audit_client::terminal_count in task_audit::terminal_multiplicity_requires_the_exact_turn
        let exact = audit_terminal_count(11, Some(11u64));
        assert(exact);
        let actual = audit_terminal_count(expected, observed);
        assert(actual == (observed.is_some() && observed.unwrap() == expected));
    }

    fn terminal_kind(event: LogEvent) {
        let completed = audit_terminal_turn(LogEvent::TurnCompleted(23));
        let interrupted = audit_terminal_turn(LogEvent::TurnInterrupted(29));
        let failed = audit_terminal_turn(LogEvent::TurnFailed(42));
        let started = audit_terminal_turn(LogEvent::TurnStarted(7));
        assert(completed == Some(23u64) && interrupted == Some(29u64) && failed == Some(42u64) && started is None); // checks audit_terminal_turn_rule with task_audit_client::terminal_kind in task_audit::all_three_log_terminal_kinds_supply_their_turn
        let actual = audit_terminal_turn(event);
        assert(event is Stopped || event is Deleted || event is Other ==> actual is None);
    }

    fn dispatch_turn(dispatch: Option<u64>) {
        let absent = audit_dispatch_turn(None);
        assert(absent == 0); // checks audit_dispatch_turn_rule with task_audit_client::dispatch_turn in task_audit::only_an_absent_dispatch_defaults_the_turn_to_zero
        let actual = audit_dispatch_turn(dispatch);
        assert(dispatch.is_some() ==> actual == dispatch.unwrap());
        assert(dispatch.is_none() ==> actual == 0);
    }

    fn agent_lookup(id: &str) {
        let query = audit_agent_query(id);
        assert(query.max_ms == 1000); // checks audit_agent_query_rule with task_audit_client::agent_lookup in task_audit::agent_evidence_query_preserves_exact_key_and_budget
        assert(query.field@ == "_id"@ && query.id@ == id@);
    }

    fn evidence_source(observed: Result<Option<u64>, AuditReadError>) {
        let broken = audit_evidence_source::<u64>(Err(AuditReadError::Invalid));
        assert(broken matches Ok(AuditEvidenceSource::ClassifyAll(label)) && label@ == "evidence_invalid"@); // checks audit_evidence_source_rule with task_audit_client::evidence_source in task_audit::only_a_missing_certified_source_selects_the_legacy_scan
        let legacy = audit_evidence_source::<u64>(Ok(None));
        assert(legacy == Ok(AuditEvidenceSource::Legacy));
        let certified = audit_evidence_source(Ok(Some(41u64)));
        assert(certified == Ok(AuditEvidenceSource::Certified(41u64)));
        let route = audit_evidence_source(observed);
        assert((route == Ok(AuditEvidenceSource::Legacy)) == (observed == Ok(None)));
    }

    fn cohort_page(lower: &str, upper: &str) {
        let page = audit_cohort_page(lower, upper);
        assert(page.limit == 10_001); // checks audit_cohort_page_rule with task_audit_client::cohort_page in task_audit::audit_cohort_query_keeps_bounds_fields_and_one_row_overread
        assert(page.index@ == "agent_command_admission_cohort"@);
        assert(page.admitted_field@ == "record.receipt.admitted_at"@ && page.tie_breaker@ == "_id"@);
        assert(page.lower_op@ == "$gte"@ && page.upper_op@ == "$lt"@ && page.sort_order == 1);
        assert(page.command_field@ == "record.receipt.envelope.command.type"@ && page.command_type@ == "message"@);
        assert(page.lower@ == lower@ && page.upper@ == upper@ && page.batch_size == 50 && page.max_ms == 1_000);
    }

    fn cohort_count(observed: u64) {
        let last = audit_cohort_count(10_000);
        assert(last); // checks audit_cohort_count_rule with task_audit_client::cohort_count in task_audit::audit_cohort_query_keeps_bounds_fields_and_one_row_overread
        let extra = audit_cohort_count(10_001);
        assert(!extra);
        let actual = audit_cohort_count(observed);
        assert(actual == (observed <= 10_000));
    }

    fn cohort_charge(current: CohortBudget, row_bytes: usize) {
        let last = audit_cohort_charge(CohortBudget { rows: 9_999, bytes: 16_777_215 }, 1);
        assert(last matches Some(value) && value.rows == 10_000 && value.bytes == 16_777_216); // checks audit_cohort_charge_rule with task_audit_client::cohort_charge in task_audit::audit_cohort_budgets_include_both_exact_limits
        let extra_byte = audit_cohort_charge(CohortBudget { rows: 9_999, bytes: 16_777_215 }, 2);
        let extra_row = audit_cohort_charge(CohortBudget { rows: 10_000, bytes: 0 }, 1);
        assert(extra_byte.is_none() && extra_row.is_none());
        let actual = audit_cohort_charge(current, row_bytes);
        assert(actual.is_some() == (current.rows < 10_000
            && current.bytes as int + row_bytes as int <= 16_777_216));
    }

    fn cohort_exhausted(expected: u64, observed: u64) {
        let shorter = audit_cohort_exhausted(9, 8);
        assert(!shorter); // checks audit_cohort_exhausted_rule with task_audit_client::cohort_exhausted in task_audit::audit_cohort_exhaustion_keeps_the_exact_snapshot_count
        let longer = audit_cohort_exhausted(9, 10);
        let exact = audit_cohort_exhausted(9, 9);
        assert(!longer && exact);
        let actual = audit_cohort_exhausted(expected, observed);
        assert(actual == (expected == observed));
    }

    fn cohort_timestamp(lower: u64, upper: u64, admitted: Option<u64>) {
        let closed = audit_cohort_timestamp(10, 20, Some(20u64));
        assert(!closed);
        let first = audit_cohort_timestamp(10, 20, Some(10u64));
        assert(first); // checks audit_cohort_timestamp_rule with task_audit_client::cohort_timestamp in task_audit::audit_cohort_timestamp_includes_start_but_excludes_end
        let missing = audit_cohort_timestamp(10, 20, None);
        assert(!missing);
        let actual = audit_cohort_timestamp(lower, upper, admitted);
        assert(actual == (admitted.is_some() && lower <= admitted.unwrap() && admitted.unwrap() < upper));
    }

    fn cohort_row_id(observed: Option<&str>) {
        proof! { reveal_strlit("c7"); reveal_strlit(""); }
        let known = audit_cohort_row_id(Some("c7"));
        assert(known matches Some(id) && id@ == "c7"@); // checks audit_cohort_row_id_rule with task_audit_client::cohort_row_id in task_audit::audit_cohort_rejects_empty_missing_and_duplicate_rows
        let empty = audit_cohort_row_id(Some(""));
        assert(empty.is_none());
        let actual = audit_cohort_row_id(observed);
        assert(match actual {
            Some(id) => observed.is_some() && observed.unwrap()@ == id@ && id@.len() > 0,
            None => observed.is_none() || observed.unwrap()@.len() == 0,
        });
    }

    fn cohort_row_unique(inserted: bool) {
        let duplicate = audit_cohort_row_unique(false);
        assert(duplicate matches Err(label) && label@ == "invalid_snapshot"@); // checks audit_cohort_row_unique_rule with task_audit_client::cohort_row_unique in task_audit::audit_cohort_rejects_empty_missing_and_duplicate_rows
        let actual = audit_cohort_row_unique(inserted);
        assert(actual.is_ok() == inserted);
    }

    fn cohort_command(inserted: bool, dispatched: bool) {
        let repeated = audit_cohort_command(false, true);
        assert(repeated matches CohortCommand::Report(label) && label@ == "duplicate_admission"@); // checks audit_cohort_command_rule with task_audit_client::cohort_command in task_audit::audit_cohort_duplicate_admission_precedes_either_command_path
        let actual = audit_cohort_command(inserted, dispatched);
        assert(match actual {
            CohortCommand::Report(label) => !inserted && label@ == "duplicate_admission"@,
            CohortCommand::Undispatched => inserted && !dispatched,
            CohortCommand::Observe => inserted && dispatched,
        });
    }

    fn cli_limits() {
        let limits = audit_cli_limits();
        assert(limits.deadline_seconds == 20); // checks audit_cli_limits_rule with task_audit_client::cli_limits in task_audit::private_audit_command_keeps_connection_and_total_limits
        assert(limits.server_selection_seconds == 3);
        assert(limits.connect_seconds == 3);
    }

    fn cli_codec<T>(phase: CliCodec, value: Option<T>) {
        let decode = audit_cli_codec::<u64>(CliCodec::Request, None);
        assert(decode matches Err(label) && label@ == "invalid_selection"@); // checks audit_cli_codec_rule with task_audit_client::cli_codec in task_audit::private_audit_keeps_exact_codec_failure_labels
        let encode = audit_cli_codec::<u64>(CliCodec::Report, None);
        assert(encode matches Err(label) && label@ == "invalid_snapshot"@);
        let actual = audit_cli_codec(phase, value);
        assert(match actual {
            Ok(output) => value == Some(output),
            Err(label) => value.is_none() && ((phase == CliCodec::Request && label@ == "invalid_selection"@)
                || (phase == CliCodec::Report && label@ == "invalid_snapshot"@)),
        });
    }

    fn snapshot_recheck<T>(report: T, expected: CollectionIdentity, observed: CollectionIdentity) {
        let changed_subtype = audit_snapshot_recheck(41u64,
            CollectionIdentity { subtype: 4, bytes: expected.bytes },
            CollectionIdentity { subtype: 3, bytes: expected.bytes });
        assert(changed_subtype matches Err(label) && label@ == "invalid_snapshot"@); // checks audit_snapshot_recheck_rule with task_audit_client::snapshot_recheck in task_audit::snapshot_recheck_compares_subtype_and_every_byte
        let same = audit_snapshot_recheck(41u64, expected, expected);
        assert(same == Ok(41u64));
        let actual = audit_snapshot_recheck(report, expected, observed);
        assert(actual.is_ok() == (
            expected.subtype == observed.subtype
                && expected.bytes@.len() == observed.bytes@.len()
                && forall|i: int| 0 <= i < expected.bytes@.len() ==> #[trigger] expected.bytes@[i] == observed.bytes@[i]
        ));
        assert(actual.is_ok() ==> actual.unwrap() == report);
    }

    fn snapshot_abort<T, E>(sample: Result<T, &'static str>, aborted: Result<(), E>) {
        let lost = audit_snapshot_abort::<u64, u8>(Err("invalid_snapshot"), Err(4u8));
        assert(lost matches Err(label) && label@ == "database"@); // checks audit_snapshot_abort_rule with task_audit_client::snapshot_abort in task_audit::failed_snapshot_abort_overrides_the_sample_result
        let restored = audit_snapshot_abort(Ok(41u64), Ok::<(), u8>(()));
        assert(restored == Ok(41u64));
        let actual = audit_snapshot_abort(sample, aborted);
        assert(aborted.is_ok() ==> actual == sample);
        assert(aborted.is_err() ==> (actual matches Err(label) && label@ == "database"@));
    }

    fn evidence_name(kind: EvidenceRead) {
        proof! {
            reveal_strlit("agent_lookup"); reveal_strlit("segmented_point_lookup");
            reveal_strlit("legacy_integrity_point_lookup"); reveal_strlit("legacy_scan");
        }
        let scan = evidence_read_name(EvidenceRead::LegacyScan);
        assert(scan@ == "legacy_scan"@); // checks evidence_read_name_rule with task_audit_client::evidence_name in task_audit::each_evidence_read_keeps_its_label
        let actual = evidence_read_name(kind);
        assert((actual@ == "legacy_scan"@) == (kind == EvidenceRead::LegacyScan));
    }

    fn partial_read(active: Option<(EvidenceRead, u64)>) {
        let cut = partial_evidence_read(Some((EvidenceRead::Agent, 1200u64)));
        assert(cut.1 == Some(1200u64)); // checks partial_evidence_read_rule with task_audit_client::partial_read in task_audit::only_an_active_read_reports_its_label_and_elapsed_time
        assert(cut.0.is_some() && cut.0.unwrap()@ == "agent_lookup"@);
        let actual = partial_evidence_read(active);
        assert(actual.0.is_some() == active.is_some() && actual.1.is_some() == active.is_some());
    }

    fn cohort_row(decoded: Result<u64, u8>) {
        let command = audit_cohort_row(Ok::<u64, u8>(7));
        assert(command == CohortRow::Process(7u64)); // checks audit_cohort_row_rule with task_audit_client::cohort_row in task_audit::a_row_that_does_not_decode_stays_in_the_report
        let invalid = audit_cohort_row(Err::<u64, u8>(1));
        assert(invalid == CohortRow::<u64>::Invalid);
        let row = audit_cohort_row(decoded);
        assert((row is Invalid) == decoded.is_err());
    }

    fn observed_evidence(evidence: Option<u64>) {
        let kept = audit_observed_evidence(Some(7u64), Ok::<(), u8>(()));
        assert(kept == Some(7u64)); // checks audit_observed_evidence_rule with task_audit_client::observed_evidence in task_audit::a_refused_observation_clears_the_evidence_for_good
        let refused = audit_observed_evidence(evidence, Err::<(), u8>(1));
        let cleared = audit_observed_evidence(None::<u64>, Ok::<(), u8>(()));
        assert(refused.is_none() && cleared.is_none());
    }

    fn response_status() {
        let queued = audit_response_status(AgentResponseStatus::Queued);
        let running = audit_response_status(AgentResponseStatus::InProgress);
        let waiting = audit_response_status(AgentResponseStatus::WaitingAction);
        let completed = audit_response_status(AgentResponseStatus::Completed);
        let failed = audit_response_status(AgentResponseStatus::Failed);
        let cancelled = audit_response_status(AgentResponseStatus::Cancelled);
        assert(queued is Queued && running is InProgress && waiting is WaitingAction && completed is Completed && failed is Failed && cancelled is Cancelled); // checks audit_response_status_rule with task_audit_client::response_status in task_audit::each_response_status_keeps_its_audit_status
    }

    fn evidence_failure() {
        let driver = audit_evidence_failure(StoredAuditFailure::Driver);
        let unavailable = audit_evidence_failure(StoredAuditFailure::Unavailable);
        let damaged = audit_evidence_failure(StoredAuditFailure::OtherDomain);
        assert(driver is Driver && unavailable is Unavailable && damaged is Invalid); // checks audit_evidence_failure_rule with task_audit_client::evidence_failure in task_audit::a_stored_error_keeps_its_kind
    }
}
