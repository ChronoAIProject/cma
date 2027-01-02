use cma_core_store::agent_log_codec::turn::{LogEvent, StoredOrdinal, TurnEvent};
use cma_core_store::agent_log_segments::conversation::retirement::rules::{retirement_closes_rule, ClosingEntry, RetirementFacts};
use cma_core_store::restart_acceptance_receipt::rules::HistoricalSource;
use cma_core_store::retained_agent_reads::*;
use cma_core_store::stored_value::StoredValue::{Absent, Malformed, Present};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn audit_encoding_keeps_the_error_and_the_budget() {
    let error = audit_tail_encoding(4, Err(7u8), 8);
    let exact = audit_tail_encoding(4, Ok::<usize, u8>(4), 8);
    let over = audit_tail_encoding(4, Ok::<usize, u8>(5), 8);
    let overflow = audit_tail_encoding(usize::MAX, Ok::<usize, u8>(1), usize::MAX);
    assert(exact == Ok(Some(8)) && over == Ok(None) && overflow == Ok(None));
    assert(error == Err(7u8)); // checks audit_tail_encoding_result with retained_agent_reads_client::audit_encoding_keeps_the_error_and_the_budget in agent_log_segments::command_evidence::points::encoding_tests::malformed_audit_entry_refuses_instead_of_discarding_the_verified_cache
}

fn retirement_checks_the_predecessor_and_the_observed_status() {
    let operation = [1u8];
    let facts = RetirementFacts {
        agent: "a",
        entry: Some(ClosingEntry { agent: "a", sequence: 3, event: LogEvent::Deleted }),
        head: 3,
        status: AgentStatus::Deleted,
        active_turn: false,
        operation: Some(&operation),
        stored_status: None,
    };
    let active = RetirementFacts { active_turn: true, ..facts };
    proof {
        reveal_strlit("a");
        reveal_strlit("deleted");
        assert(facts.operation is Some && facts.operation->0@.len() == 1);
        assert(retirement_closes_rule(facts, true));
        assert(exists |accepted: bool| #[trigger] retirement_closes_rule(facts, accepted) && accepted);
        assert(retirement_closes_rule(active, false));
        assert(!(exists |accepted: bool| #[trigger] retirement_closes_rule(active, accepted) && accepted));
        assert(retirement_closes_rule(RetirementFacts { stored_status: Some("deleted"), ..facts }, false));
    }
    let refused = observed_retirement_status(active, Malformed);
    let unreadable = observed_retirement_status(facts, Malformed);
    let missing = observed_retirement_status(facts, Absent);
    let closed = observed_retirement_status(facts, Present("deleted"));
    assert(refused == Ok(false) && missing == Ok(true) && closed == Ok(false));
    assert(unreadable is Err); // checks observed_retirement_status_result with retained_agent_reads_client::retirement_checks_the_predecessor_and_the_observed_status in agent_log_segments::conversation::retirement::stored_status_tests::malformed_retirement_status_refuses_only_after_the_predecessor_checks
}

fn retirement_header_preserves_absence_errors_and_identity() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let both_malformed = observed_retirement_header(Malformed, Malformed, "row", "a");
    let bad_agent = observed_retirement_header(Absent, Malformed, "row", "a");
    let missing = observed_retirement_header(Absent, Present("a"), "row", "a");
    let foreign = observed_retirement_header(Present("row"), Present("b"), "row", "a");
    let exact = observed_retirement_header(Present("row"), Present("a"), "row", "a");
    assert(missing is UseLegacy && foreign == RetirementTailHeaderRead::ReadEntry(false)
        && exact == RetirementTailHeaderRead::ReadEntry(true) && bad_agent is MalformedAgentId);
    assert(both_malformed is MalformedRowId); // checks observed_retirement_header_result with retained_agent_reads_client::retirement_header_preserves_absence_errors_and_identity in sandbox_storage::retirement_log_tail::prefetched_read_tests::malformed_prefetched_tail_refuses_instead_of_reading_legacy
}

fn unindexed_coordinates_still_check_the_turn_field_type() {
    let missing = observed_turn_coordinates(7, StoredOrdinal::Missing, Absent, TurnEvent::Other);
    let null_ordinal = observed_turn_coordinates(7, StoredOrdinal::Null, Present("7"), TurnEvent::Other);
    let malformed = observed_turn_coordinates(7, StoredOrdinal::Missing, Malformed, TurnEvent::Other);
    assert(missing && null_ordinal);
    assert(!malformed); // checks observed_turn_coordinates_result with retained_agent_reads_client::unindexed_coordinates_still_check_the_turn_field_type in agent_log_codec::tests::malformed_turn_id_refuses_an_unindexed_row
}

fn historical_codec_distinguishes_an_unreadable_tag() {
    proof {
        reveal_strlit("deleted");
        reveal_strlit("work_step_completed");
        reveal_strlit("work_step_failed");
    }
    let missing = observed_historical_log_tag(Absent);
    let ordinary = observed_historical_log_tag(Present("deleted"));
    let historical = observed_historical_log_tag(Present("work_step_completed"));
    let malformed = observed_historical_log_tag(Malformed);
    assert(missing is Current && ordinary is Current && historical is Historical);
    assert(malformed is Malformed); // checks observed_historical_log_tag_result with retained_agent_reads_client::historical_codec_distinguishes_an_unreadable_tag in agent_log_codec::tests::malformed_historical_tag_refuses_before_the_ordinary_codec
}

fn pickup_reads_only_a_present_document() {
    let read = |document: u8| -> (result: Result<u8, u8>)
        ensures result == Ok(document)
    { Ok(document) };
    let missing = observed_interrupt_lane(Absent, read);
    let present = observed_interrupt_lane(Present(4u8), read);
    let malformed = observed_interrupt_lane(Malformed, read);
    assert(missing == Ok(None) && present == Ok(Some(Ok(4u8))));
    assert(malformed is Err); // checks observed_interrupt_lane_result with retained_agent_reads_client::pickup_reads_only_a_present_document in agent_commands::pickup_page::lane_read_tests::malformed_pickup_lane_refuses_without_the_ordinary_checked_read
}

fn restart_checks_current_discriminants_before_historical_source(conversation: &str)
    requires conversation@.len() > 0,
{
    let original = HistoricalSource {
        fields: 7,
        conversation: Some(conversation),
        runtime: true, open: true, close: true,
        worktree: Some(1), workspace: Some(2), sandbox: Some(3),
    };
    let legacy = observed_restart_outcome(Present(RestartOutcomeSource {
        stop_present: false, qualified_runtime_present: false, historical: original,
    }));
    let current = observed_restart_outcome(Present(RestartOutcomeSource {
        stop_present: true, qualified_runtime_present: false, historical: original,
    }));
    let qualifying = observed_restart_outcome(Present(RestartOutcomeSource {
        stop_present: false, qualified_runtime_present: true, historical: original,
    }));
    let malformed = observed_restart_outcome(Malformed);
    let missing = observed_restart_outcome(Absent);
    assert(legacy is Historical && qualifying is Current && malformed is Malformed && missing is Malformed);
    assert(current is Current); // checks observed_restart_outcome_result with retained_agent_reads_client::restart_checks_current_discriminants_before_historical_source in restart_acceptance_receipt::malformed_current_restart_source_cannot_enter_the_historical_codec
}

}
