use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::agent_log_segments::conversation::retirement::rules::{lease_of, FenceCell, LeaseCell, StoredLease};
use cma_core_store::agent_log_segments::conversation::rules::{probed_capacity, CapacityProbe};
use cma_core_store::agent_log_segments::output_record_rules::*;
use cma_core_store::agent_log_storage::complete_scan::rules::{named_failure, Failure};
use cma_core_store::agent_log_storage::legacy_proof::rules::{prefix_result, ProofResult};
use cma_core_store::agent_log_storage::publication_admission::rules::counters_signed;
use cma_core_store::conversation_interrupt_timing::rules::finished_outcome;
use cma_core_store::sandbox_storage::event_rules::{marker_of, MarkerCell, RenewalMarker};
use cma_core_store::store_error_name::StoreErrorName;
use cma_core_store::work_schema::active_receiver_renewal::rules::{expiry_terms, latest_expiry};
use vstd::prelude::*;

verus! {

pub fn a_scan_has_four_failure_classes() {
    let corrupt = named_failure(Some(StoreErrorName::Corrupt));
    let conflict = named_failure(Some(StoreErrorName::SequenceConflict));
    let full = named_failure(Some(StoreErrorName::AgentLogCapacityExceeded));
    let plain = named_failure(Some(StoreErrorName::Conflict));
    let driver = named_failure(None);
    assert(corrupt is Corrupt && conflict is Conflict && full is Capacity && plain is Other && driver is Other); // checks complete_scan_failure_rule with agent_log_rows_client::a_scan_has_four_failure_classes in agent_log_refusals::a_scan_and_an_audit_name_every_refusal
}

pub fn only_a_full_log_exceeds_the_probe() {
    let fits = probed_capacity(Ok(()));
    let full = probed_capacity(Err(StoreErrorName::AgentLogCapacityExceeded));
    let other = probed_capacity(Err(StoreErrorName::LimitReached));
    assert(fits is Fits && full is Exceeded && other is Failed); // checks conversation_probe_rule with agent_log_rows_client::only_a_full_log_exceeds_the_probe in agent_log_conversation::only_a_full_segment_is_a_capacity_answer
}

pub fn a_prefix_check_has_four_results() {
    let proved = prefix_result(Ok(true));
    let unproved = prefix_result(Ok(false));
    let corrupt = prefix_result(Err(Some(StoreErrorName::Corrupt)));
    let refused = prefix_result(Err(Some(StoreErrorName::Unavailable)));
    let driver = prefix_result(Err(None));
    assert(proved is Proved && unproved is Unproved && corrupt is Corrupt && refused is Refused && driver is Refused); // checks legacy_prefix_result_rule with agent_log_rows_client::a_prefix_check_has_four_results in agent_log_legacy_proof::a_prefix_check_has_four_results
}

pub fn each_bind_result_has_its_outcome() {
    let bound = finished_outcome(Ok(()));
    let conflict = finished_outcome(Err(StoreErrorName::Conflict));
    let sequence = finished_outcome(Err(StoreErrorName::SequenceConflict));
    let away = finished_outcome(Err(StoreErrorName::Unavailable));
    let other = finished_outcome(Err(StoreErrorName::Corrupt));
    assert(bound@ == "committed"@ && conflict@ == "conflict"@ && sequence@ == "sequence_conflict"@ && away@ == "unavailable"@ && other@ == "failed"@); // checks interrupt_outcome_rule with agent_log_rows_client::each_bind_result_has_its_outcome in agent_log_rows::each_store_error_has_its_own_name_and_interrupt_outcome
}

pub fn a_stored_lease_keeps_either_width(fence: i32) {
    let missing = lease_of(LeaseCell::Missing);
    let null = lease_of(LeaseCell::Null);
    let short = lease_of(LeaseCell::Record(FenceCell::Int32(fence)));
    let long = lease_of(LeaseCell::Record(FenceCell::Int64(9)));
    let empty = lease_of(LeaseCell::Record(FenceCell::Missing));
    let text = lease_of(LeaseCell::Record(FenceCell::Other));
    let other = lease_of(LeaseCell::Other);
    assert(missing is Absent && null is Absent && short == StoredLease::Fence(fence as i64) && long == StoredLease::Fence(9) && empty is Unfenced && text is Unfenced && other is Other); // checks retirement_stored_lease_rule with agent_log_rows_client::a_stored_lease_keeps_either_width in agent_log_retirement::a_stored_lease_keeps_its_fence
}

pub fn all_three_counters_are_signed() {
    let all = counters_signed(true, true, true);
    let format = counters_signed(false, true, true);
    let revision = counters_signed(true, false, true);
    let sequence = counters_signed(true, true, false);
    assert(all && !format && !revision && !sequence); // checks admission_counters_rule with agent_log_rows_client::all_three_counters_are_signed in agent_log_rows::an_admission_needs_three_signed_counters
}

pub fn only_true_sets_the_renewal_marker() {
    let missing = marker_of(MarkerCell::Missing);
    let set = marker_of(MarkerCell::Boolean(true));
    let unset = marker_of(MarkerCell::Boolean(false));
    let other = marker_of(MarkerCell::Other);
    assert(missing is Missing && set is Set && unset is Invalid && other is Invalid); // checks renewal_marker_rule with agent_log_rows_client::only_true_sets_the_renewal_marker in sandbox_event_storage::every_stored_renewal_marker_keeps_its_own_name
}

pub fn the_latest_term_is_the_new_expiry() {
    let terms = expiry_terms(5_000);
    let ghost stored = latest_expiry(terms, 9_000, 1_000);
    let ghost requested = latest_expiry(terms, 4_000, 1_000);
    let ghost clock = latest_expiry(terms, 4_000, 7_000);
    assert(stored == 9_000 && requested == 5_000 && clock == 10_000); // checks receiver_expiry_rule with agent_log_rows_client::the_latest_term_is_the_new_expiry in agent_log_rows::the_new_expiry_has_three_terms
}

pub fn three_records_become_output_rows(call: &str) {
    let turn = output_record_row(RecordCase::TurnOutput(4));
    let change = output_record_row(RecordCase::OutputChange((4, 2)));
    let far = output_record_row(RecordCase::OutputChange((4, u64::MAX)));
    let tool = output_record_row(RecordCase::ToolOutput((4, call)));
    let message = output_record_row(RecordCase::Message);
    assert(turn is Some && change is Some && tool is Some);
    assert(turn->0.key == OutputKey::Turn(4) && turn->0.kind@ == "turn_output"@ && turn->0.position is None);
    assert(tool->0.key == OutputKey::Tool { turn: 4, call } && tool->0.kind@ == "tool_output"@ && tool->0.position is None);
    assert(change->0.kind@ == "output_change"@ && change->0.position == Some((4i64, 2i64)) && far is None && message is None); // checks output_record_row_rule with agent_log_rows_client::three_records_become_output_rows in agent_log_rows::an_output_row_keeps_its_kind_key_position_and_budget
}

pub fn an_output_row_has_a_budget() {
    let last = output_row_fits(262_144);
    let over = output_row_fits(262_145);
    assert(last && !over); // checks output_record_budget_rule with agent_log_rows_client::an_output_row_has_a_budget in agent_log_rows::an_output_row_keeps_its_kind_key_position_and_budget
}

pub fn a_turn_start_wins_over_an_open_index() {
    let start = output_fold_step(LogEvent::TurnStarted(4), Some(7u8));
    let skipped = output_fold_step::<u8>(LogEvent::Other, None);
    let open = output_fold_step(LogEvent::TurnCompleted(4), Some(7u8));
    assert(start is Start && skipped is Skip && open == FoldStep::Advance(7u8)); // checks output_fold_step_rule with agent_log_rows_client::a_turn_start_wins_over_an_open_index in agent_log_rows::an_entry_starts_skips_or_advances_the_index
}

pub fn the_index_row_comes_first() {
    let all = output_rows(1u8, Some(2u8), Some(3u8));
    let tool = output_rows(1u8, None, Some(3u8));
    let one = output_rows(1u8, None, None);
    assert(all@.len() == 3 && all@[0] == 1 && all@[1] == 2 && all@[2] == 3 && tool@.len() == 2 && tool@[0] == 1 && tool@[1] == 3 && one@.len() == 1); // checks output_rows_rule with agent_log_rows_client::the_index_row_comes_first in agent_log_rows::an_entry_starts_skips_or_advances_the_index
}

pub fn only_a_tool_record_is_returned() {
    let absent = stored_tool_row::<u8, u8, u8>(None);
    let tool = stored_tool_row::<u8, u8, u8>(Some(RecordCase::ToolOutput(3)));
    let turn = stored_tool_row::<u8, u8, u8>(Some(RecordCase::TurnOutput(3)));
    let queued = stored_tool_row::<u8, u8, u8>(Some(RecordCase::Queued));
    assert(absent is Absent && tool == ToolRow::Stored(3u8) && turn is Refused && queued is Refused); // checks stored_tool_row_rule with agent_log_rows_client::only_a_tool_record_is_returned in agent_log_writer_commit::stored_output_rows_are_seen_as_their_own_kind
}

}
