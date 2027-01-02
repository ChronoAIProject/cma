use cma_kit_mongo::integer::{signed_fits, signed_value, unsigned_fits, unsigned_value};
use cma_kit_mongo::topology::check::{
    check_transaction_server, transaction_server_supported, TopologyRefusal,
};
use cma_kit_mongo::transactions::{
    body_retry, body_retry_rule, commit_failure, commit_failure_rule, commit_step,
    commit_step_rule, duplicate_key, duplicate_key_rule, failure_label, failure_label_rule,
    repeat_unknown, repeat_unknown_rule, reported_driver_code, reported_driver_code_rule,
    CommitEvent, CommitFailure, CommitResolution, CommitStep, DriverCodeSource, DuplicateKeySource,
    FailureLabel,
};
use vstd::prelude::*;

include!("driver_boundaries_client.rs");
include!("index_inventory_client.rs");
include!("record_version_client.rs");
include!("retry_session_client.rs");

verus! {
    pub fn check_reported_driver_code(input: DriverCodeSource) {
        let ghost evidence = input;
        let result = reported_driver_code(input);
        let ghost expected = match evidence {
            DriverCodeSource::Other => None,
            DriverCodeSource::Command(code) | DriverCodeSource::Write(code)
            | DriverCodeSource::WriteConcern(code) => Some(code),
        };
        assert(result == expected); // checks reported_driver_code_rule as driver-code with check_reported_driver_code in transaction_classification::driver_code_keeps_top_level_payloads
        assert(reported_driver_code_rule(DriverCodeSource::Command(i32::MIN), Some(i32::MIN)));
        assert(!reported_driver_code_rule(DriverCodeSource::Command(i32::MIN), Some(0)));
        assert(reported_driver_code_rule(DriverCodeSource::Write(i32::MAX), Some(i32::MAX)));
        assert(!reported_driver_code_rule(DriverCodeSource::Write(i32::MAX), None));
        assert(reported_driver_code_rule(DriverCodeSource::WriteConcern(11_000), Some(11_000)));
        assert(!reported_driver_code_rule(DriverCodeSource::WriteConcern(11_000), None));
        assert(reported_driver_code_rule(DriverCodeSource::WriteConcern(-1i32), Some(-1i32)));
        assert(!reported_driver_code_rule(DriverCodeSource::WriteConcern(-1i32), Some(1)));
        assert(reported_driver_code_rule(DriverCodeSource::Other, None));
        assert(!reported_driver_code_rule(DriverCodeSource::Other, Some(11_000)));
    }

    pub fn check_commit_failure<E>(unknown: bool, transient: bool, error: E) {
        let ghost original = error;
        let result = commit_failure(unknown, transient, error);
        let ghost expected = if unknown {
            CommitFailure::Unknown(original)
        } else if transient {
            CommitFailure::Transient(original)
        } else {
            CommitFailure::Failed(original)
        };
        assert(result == expected); // checks commit_failure_rule as commit-failure with check_commit_failure in transaction_classification::commit_classification_keeps_driver_error_and_uncertainty
        assert(commit_failure_rule(true, false, 63u8, CommitFailure::Unknown(63u8)));
        assert(!commit_failure_rule(true, false, 63u8, CommitFailure::Unknown(64u8)));
        assert(commit_failure_rule(true, true, 64u8, CommitFailure::Unknown(64u8)));
        assert(!commit_failure_rule(true, true, 64u8, CommitFailure::Transient(64u8)));
        assert(commit_failure_rule(false, true, 112u8, CommitFailure::Transient(112u8)));
        assert(!commit_failure_rule(false, true, 112u8, CommitFailure::Failed(112u8)));
        assert(commit_failure_rule(false, false, 11_000i32, CommitFailure::Failed(11_000i32)));
        assert(!commit_failure_rule(false, false, 11_000i32, CommitFailure::Failed(112i32)));
    }

    pub fn check_transient_payload(error: i32) {
        let result = commit_failure(false, true, error);
        assert(result == CommitFailure::Transient(error)); // checks commit_failure_rule as commit-payload with check_transient_payload in transaction_classification::commit_classification_keeps_driver_error_and_uncertainty definition of transactions::rules::commit_failure
        assert(!commit_failure_rule(false, true, 112i32, CommitFailure::Transient(64i32)));
    }

    pub fn check_signed(input: u64) {
        let result = signed_value(input);
        assert(result == if input <= 9_223_372_036_854_775_807u64 { Some(input as i64) } else { None }); // checks signed_fits as signed-range with check_signed in integer_bounds_and_errors
        assert(signed_fits(9_223_372_036_854_775_807u64, Some(9_223_372_036_854_775_807i64)));
        assert(!signed_fits(9_223_372_036_854_775_807u64, None));
        assert(signed_fits(9_223_372_036_854_775_808u64, None));
        assert(!signed_fits(9_223_372_036_854_775_808u64, Some(-9_223_372_036_854_775_808i64)));
    }

    pub fn check_unsigned(input: i64) {
        let result = unsigned_value(input);
        assert(result == if input >= 0 { Some(input as u64) } else { None }); // checks unsigned_fits as unsigned-range with check_unsigned in integer_bounds_and_errors
        assert(unsigned_fits(0, Some(0)));
        assert(!unsigned_fits(0, None));
        assert(unsigned_fits(-1i64, None));
        assert(!unsigned_fits(-1i64, Some(18_446_744_073_709_551_615u64)));
    }

    pub fn check_duplicate_key(input: DuplicateKeySource) {
        let ghost evidence = input;
        let result = duplicate_key(input);
        let ghost expected = match evidence {
            DuplicateKeySource::Write(code) | DuplicateKeySource::Command(code) => code == 11_000,
            DuplicateKeySource::Batch { codes, write_concern_failed, has_source_error } =>
                codes@.len() > 0 && !write_concern_failed && !has_source_error
                    && !(exists |i: int| 0 <= i < codes@.len() && codes@[i] != 11_000),
            DuplicateKeySource::WriteConcern | DuplicateKeySource::Other => false,
        };
        assert(result == expected); // checks duplicate_key_rule as duplicate-key with check_duplicate_key in only_code_11000_reports_a_taken_sequence
        assert(duplicate_key_rule(DuplicateKeySource::Command(11_000), true));
        assert(!duplicate_key_rule(DuplicateKeySource::Write(11_000), false));
        assert(duplicate_key_rule(DuplicateKeySource::Command(10_999), false));
        assert(duplicate_key_rule(DuplicateKeySource::Write(11_001), false));
        assert(duplicate_key_rule(DuplicateKeySource::WriteConcern, false));
        assert(!duplicate_key_rule(DuplicateKeySource::Other, true));
    }

    pub fn check_failure_label(unknown: bool, transient: bool) {
        let result = failure_label(unknown, transient);
        let expected = match (unknown, transient) {
            (false, false) => FailureLabel::Failed,
            (false, true) => FailureLabel::Transient,
            (true, false) | (true, true) => FailureLabel::Unknown,
        };
        assert(result == expected); // checks failure_label_rule as failure-label with check_failure_label in unknown_commit_label_wins
        assert(failure_label_rule(false, true, FailureLabel::Transient));
        assert(!failure_label_rule(true, true, FailureLabel::Transient));
        assert(failure_label_rule(true, true, FailureLabel::Unknown));
        assert(failure_label_rule(true, false, FailureLabel::Unknown));
        assert(!failure_label_rule(true, false, FailureLabel::Failed));
        assert(failure_label_rule(false, false, FailureLabel::Failed));
    }

    pub fn check_body_retry(unknown: bool, transient: bool, duplicate: bool) {
        let result = body_retry(unknown, transient, duplicate);
        let expected = match (unknown, transient, duplicate) {
            (false, true, _) | (false, false, true) => true,
            _ => false,
        };
        assert(result == expected); // checks body_retry_rule as body-retry with check_body_retry in unknown_commit_label_wins
        assert(body_retry_rule(false, false, true, true));
        assert(!body_retry_rule(false, false, true, false));
        assert(body_retry_rule(false, true, false, true));
        assert(body_retry_rule(false, false, false, false));
        assert(body_retry_rule(false, true, true, true));
        assert(body_retry_rule(true, false, false, false));
        assert(body_retry_rule(true, false, true, false));
        assert(body_retry_rule(true, true, false, false));
        assert(body_retry_rule(true, true, true, false));
        assert(!body_retry_rule(true, false, true, true));
    }

    pub fn check_repeat_unknown(attempt: usize) {
        let result = repeat_unknown(attempt);
        assert(result == (attempt < 4)); // checks repeat_unknown_rule as repeat-unknown with check_repeat_unknown in commit_reuses_one_operation_and_preserves_uncertainty
        assert(repeat_unknown_rule(3, true));
        assert(!repeat_unknown_rule(3, false));
        assert(repeat_unknown_rule(4, false));
        assert(!repeat_unknown_rule(4, true));
        assert(repeat_unknown_rule(usize::MAX, false));
    }

    pub fn check_commit_step<E>(event: CommitEvent<E>) {
        let ghost input = event;
        let result = commit_step(event);
        let ghost expected = match input {
            CommitEvent::Start => CommitStep::Attempt(0),
            CommitEvent::Reply { attempt, outcome } => match (attempt, outcome) {
                (_, Ok(())) => CommitStep::Done(CommitResolution::Committed),
                (0, Err(CommitFailure::Transient(error))) =>
                    CommitStep::Done(CommitResolution::Retry(error)),
                (0, Err(CommitFailure::Failed(error))) =>
                    CommitStep::Done(CommitResolution::Failed(error)),
                (_, Err(CommitFailure::Unknown(error))) if attempt < 4 => CommitStep::Repeat {
                    next_attempt: (attempt as int + 1) as usize,
                    error,
                },
                (_, Err(CommitFailure::Unknown(error) | CommitFailure::Transient(error) | CommitFailure::Failed(error))) =>
                    CommitStep::Done(CommitResolution::Unknown(error)),
            },
        };
        assert(result == expected); // checks commit_step_rule as commit-step with check_commit_step in commit_reuses_one_operation_and_preserves_uncertainty
        let ghost fourth = CommitEvent::Reply { attempt: 3, outcome: Err(CommitFailure::Unknown(31u8)) };
        assert(commit_step_rule(fourth, CommitStep::Repeat { next_attempt: 4, error: 31u8 }));
        assert(!commit_step_rule(fourth, CommitStep::Repeat { next_attempt: 4, error: 41u8 }));
        let ghost fifth = CommitEvent::Reply { attempt: 4, outcome: Err(CommitFailure::Unknown(41u8)) };
        assert(commit_step_rule(fifth, CommitStep::Done(CommitResolution::Unknown(41u8))));
        assert(!commit_step_rule(fifth, CommitStep::Repeat { next_attempt: 5, error: 41u8 }));
        let ghost later_failure = CommitEvent::Reply { attempt: 1, outcome: Err(CommitFailure::Failed(19u8)) };
        assert(commit_step_rule(later_failure, CommitStep::Done(CommitResolution::Unknown(19u8))));
        assert(!commit_step_rule(later_failure, CommitStep::Done(CommitResolution::Failed(19u8))));
        assert(commit_step_rule(
            CommitEvent::Reply { attempt: 0, outcome: Err(CommitFailure::Transient(7u8)) },
            CommitStep::Done(CommitResolution::Retry(7u8)),
        ));
        assert(commit_step_rule::<u8>(
            CommitEvent::Reply { attempt: 4, outcome: Ok(()) },
            CommitStep::Done(CommitResolution::Committed),
        ));
    }

    pub fn check_commit_start() {
        let result = commit_step::<u8>(CommitEvent::Start);
        assert(result == CommitStep::Attempt(0)); // checks commit_step_rule as commit-start with check_commit_start in transaction_commit::commit_returns_the_original_terminal_reply definition of transactions::rules::commit_step
        assert(commit_step_rule::<u8>(CommitEvent::Start, CommitStep::Attempt(0)));
        assert(!commit_step_rule::<u8>(CommitEvent::Start, CommitStep::Attempt(1)));
    }

    pub fn check_commit_advance() {
        let reply = CommitEvent::Reply { attempt: 0, outcome: Err(CommitFailure::Unknown(17u8)) };
        let result = commit_step(reply);
        assert(result == CommitStep::Repeat { next_attempt: 1, error: 17u8 }); // checks commit_step_rule as commit-advance with check_commit_advance in transaction_commit::commit_returns_the_original_terminal_reply definition of transactions::rules::commit_step
        let ghost first = CommitEvent::Reply { attempt: 0, outcome: Err(CommitFailure::Unknown(17u8)) };
        assert(commit_step_rule(first, CommitStep::Repeat { next_attempt: 1, error: 17u8 }));
        assert(!commit_step_rule(first, CommitStep::Repeat { next_attempt: 0, error: 17u8 }));
        match result {
            CommitStep::Repeat { next_attempt, .. } => {
                let outcome = Err(CommitFailure::Transient(29u8));
                let terminal = commit_step(CommitEvent::Reply { attempt: next_attempt, outcome });
                assert(terminal == CommitStep::Done(CommitResolution::Unknown(29u8)));
            },
            _ => assert(false),
        }
    }

    pub fn check_topology_server(
        has_set_name: bool,
        msg: Option<&str>,
        max_wire_version: Option<i64>,
    ) {
        let result = check_transaction_server(has_set_name, msg, max_wire_version);
        let ghost is_mongos = match msg {
            Some(message) => message@ == "isdbgrid"@,
            None => false,
        };
        let ghost expected = match (has_set_name || is_mongos, max_wire_version) {
            (false, _) => Err(TopologyRefusal::Standalone),
            (true, None) => Err(TopologyRefusal::MissingMaxWireVersion),
            (true, Some(version)) => if version >= 13 {
                Ok(())
            } else {
                Err(TopologyRefusal::UnsupportedMaxWireVersion(version))
            },
        };
        assert(result == expected); // checks transaction_server_supported as topology-server with check_topology_server in topology_rules_and_errors_preserve_precedence
        proof {
            reveal_strlit("isdbgrid");
            reveal_strlit("ISDBGRID");
            reveal_strlit("isdbgrid ");
            reveal_strlit(" isdbgrid");
        }
        assert(transaction_server_supported(true, None, Some(13i64), Ok(())));
        assert(!transaction_server_supported(true, None, Some(13i64), Err(TopologyRefusal::UnsupportedMaxWireVersion(13i64))));
        assert(transaction_server_supported(true, None, Some(12i64), Err(TopologyRefusal::UnsupportedMaxWireVersion(12i64))));
        assert(!transaction_server_supported(true, None, Some(12i64), Ok(())));
        assert(transaction_server_supported(false, Some("isdbgrid"), Some(13i64), Ok(())));
        assert(!transaction_server_supported(false, Some("isdbgrid"), Some(13i64), Err(TopologyRefusal::Standalone)));
        assert(transaction_server_supported(false, Some("ISDBGRID"), Some(13i64), Err(TopologyRefusal::Standalone)));
        assert(!transaction_server_supported(false, Some("ISDBGRID"), Some(13i64), Ok(())));
        assert(transaction_server_supported(false, Some("isdbgrid "), Some(13i64), Err(TopologyRefusal::Standalone)));
        assert(transaction_server_supported(false, Some(" isdbgrid"), Some(13i64), Err(TopologyRefusal::Standalone)));
        assert(transaction_server_supported(false, None, None, Err(TopologyRefusal::Standalone)));
        assert(transaction_server_supported(false, None, Some(12i64), Err(TopologyRefusal::Standalone)));
        assert(transaction_server_supported(true, None, None, Err(TopologyRefusal::MissingMaxWireVersion)));
        assert(!transaction_server_supported(true, None, None, Ok(())));
    }
}

#[path = "guarded_write_rules_client.rs"]
mod guarded_write_rules_client;

#[path = "guarded_mutation_client.rs"]
mod guarded_mutation_client;
