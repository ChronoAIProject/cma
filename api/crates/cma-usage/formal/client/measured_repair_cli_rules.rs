use cma_usage::measured_repair_cli_rules::*;
use vstd::prelude::*;
use cma_usage::completeness_contract::text_valid;
use cma_usage::measured_replay_rules::measured_replay_decimal_rule;
use cma_usage::usage_outbox_rules::decimal_prefix;

verus! {
pub fn repair_requires_one_explicit_mode_before_parsing_the_minute() {
    proof {
        reveal_strlit("--repair-measured-usage");
        reveal_strlit("--apply");
        reveal_strlit("--dry-run");
        reveal_strlit("--typo");
        reveal_strlit("--check");
    }
    let apply = measured_repair_command(&["--repair-measured-usage", "s", "120", "e", "p", "--apply"]);
    let preview = measured_repair_command(&["--repair-measured-usage", "s", "120", "e", "p", "--dry-run"]);
    let unknown = measured_repair_command(&["--repair-measured-usage", "s", "bad", "e", "p", "--typo"]);
    let short = measured_repair_command(&["--repair-measured-usage", "s"]);
    let other = measured_repair_command(&["--check"]);
    let ghost apply_fields = apply matches MeasuredRepairCommand::Repair(p)
        && p.source == "s" && p.minute == "120" && p.evidence == "e" && p.predecessor == "p" && p.apply;
    let ghost is_preview = preview matches MeasuredRepairCommand::Repair(p) && !p.apply;
    let ghost invalid_mode = unknown matches MeasuredRepairCommand::Refused(reason) && reason == "explicit repair mode required";
    let ghost wrong_arity = short matches MeasuredRepairCommand::Refused(reason)
        && reason == "usage: --repair-measured-usage SOURCE_STREAM MINUTE_SECONDS EVIDENCE_DIGEST PREDECESSOR_EVENT --dry-run|--apply";
    assert(apply_fields && is_preview && invalid_mode && wrong_arity && other is Ignore); // checks measured_repair_command_rule as measured_repair_command with measured_repair_cli_rules::repair_requires_one_explicit_mode_before_parsing_the_minute in measured_repair_cli_boundary::explicit_repair_mode_precedes_minute_parsing
}

pub fn repair_minute_accepts_plus_and_padding_but_rejects_a_negative() {
    let padded = [b'+', b'0', b'7'];
    let signed = [b'-', b'7'];
    let bare_plus = [b'+'];
    let positive = measured_repair_minute_argument(&padded);
    let negative = measured_repair_minute_argument(&signed);
    let empty = measured_repair_minute_argument(&bare_plus);
    proof {
        reveal_with_fuel(decimal_prefix, 4);
        assert(padded@.subrange(1, 3) =~= seq![b'0', b'7']);
        assert forall |i: int| 1 <= i <= 3 implies
            #[trigger] decimal_prefix(padded@.subrange(1, i)) <= u128::MAX by {
            if i == 1 {
                assert(padded@.subrange(1, i) =~= Seq::<u8>::empty());
            } else if i == 2 {
                assert(padded@.subrange(1, i) =~= seq![b'0']);
            }
        }
        assert(measured_replay_decimal_rule(padded@, Some(7)));
        assert forall |value: u128| #[trigger] measured_replay_decimal_rule(padded@, Some(value))
            implies value == 7 by {}
        assert(signed@[0] == b'-');
    }
    assert(positive == Some(7) && negative.is_none() && empty.is_none()); // checks measured_repair_minute_argument_rule as measured_repair_minute_argument with measured_repair_cli_rules::repair_minute_accepts_plus_and_padding_but_rejects_a_negative in measured_repair_cli_boundary::minute_parser_matches_rust_unsigned_decimal
}

pub fn reject_period_and_unicode_whitespace_in_database_name() {
    proof { reveal_strlit("."); reveal_strlit("\u{2003}"); reveal_strlit(""); }
    let period = measured_repair_database_name(".");
    let unicode_space = measured_repair_database_name("\u{2003}");
    let empty = measured_repair_database_name("");
    assert(!period && !unicode_space && !empty); // checks measured_repair_database_name_rule as measured_repair_database_name with measured_repair_cli_rules::reject_period_and_unicode_whitespace_in_database_name in measured_repair_cli_boundary::database_name_keeps_legacy_byte_and_character_limits
}

pub fn namespace_and_issuer_each_need_admission(namespace: &str, good_issuer: &str, empty: &str)
    requires text_valid(namespace@), text_valid(good_issuer@), empty@ == Seq::<char>::empty(),
{
    let accepted = measured_repair_producer(namespace, good_issuer);
    let missing_issuer = measured_repair_producer(namespace, empty);
    let missing_namespace = measured_repair_producer(empty, good_issuer);
    assert(accepted && !missing_issuer && !missing_namespace); // checks measured_repair_producer_rule as measured_repair_producer with measured_repair_cli_rules::namespace_and_issuer_each_need_admission in measured_repair_cli_boundary::producer_names_keep_their_original_text_contract
}

pub fn timeout_reports_an_uncertain_outcome_separately_from_refusal() {
    let timed_out = measured_repair_report::<u8>(None, true);
    let refused = measured_repair_report(Some(Err(7u8)), true);
    let pending_dry_run = measured_repair_report(Some(Ok::<bool, u8>(false)), false);
    let ghost pending = pending_dry_run matches Ok(report) && !report.complete && report.dry_run;
    assert(pending && timed_out == Err("repair outcome uncertain; retry the same request") && refused == Err("repair refused or incomplete; retain the exact request and inspect evidence")); // checks measured_repair_report_rule as measured_repair_report with measured_repair_cli_rules::timeout_reports_an_uncertain_outcome_separately_from_refusal in measured_repair_cli_boundary::command_preserves_repair_timeout_refusal_and_dry_run_output
}
}
