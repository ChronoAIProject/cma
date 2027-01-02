use crate::agent_log_codec::{
    historical::retained_event_tag_rule,
    turn::stored_turn_read_rule,
};
use crate::agent_log_segments::{
    command_evidence::rules::command_evidence_budget_rule,
    conversation::retirement::rules::retirement_closes_rule,
};
use crate::restart_acceptance_receipt::rules::restart_historical_source_rule;
use crate::sandbox_storage::retirement_log_tail::rules::retirement_tail_header_rule;

verus! {

pub open spec fn audit_tail_encoding_result<E>(
    retained: usize, encoded: Result<usize, E>, limit: usize, result: Result<Option<usize>, E>,
) -> bool {
    match encoded {
        Ok(size) => result matches Ok(total)
            && command_evidence_budget_rule(retained, size, limit, total),
        Err(error) => result == Err(error),
    }
}

pub open spec fn observed_retirement_status_result<'a>(
    facts: RetirementFacts<'a>, status: StoredValue<&'a str>, result: Result<bool, ()>,
) -> bool {
    let candidate = RetirementFacts { stored_status: None, ..facts };
    let eligible = exists |accepted: bool| #[trigger] retirement_closes_rule(candidate, accepted) && accepted;
    if eligible {
        match status {
            StoredValue::Absent => result matches Ok(accepted) && accepted,
            StoredValue::Present(status) => result matches Ok(accepted)
                && retirement_closes_rule(RetirementFacts { stored_status: Some(status), ..facts }, accepted),
            StoredValue::Malformed => result is Err,
        }
    } else {
        result matches Ok(accepted) && !accepted
    }
}

pub open spec fn observed_retirement_header_result(
    row: StoredValue<&str>, agent: StoredValue<&str>, expected_row: &str, expected_agent: &str,
    result: RetirementTailHeaderRead,
) -> bool {
    match (row, agent) {
        (StoredValue::Malformed, _) => result is MalformedRowId,
        (_, StoredValue::Malformed) => result is MalformedAgentId,
        (StoredValue::Absent, _) | (_, StoredValue::Absent) => result is UseLegacy,
        (StoredValue::Present(row), StoredValue::Present(agent)) => result matches RetirementTailHeaderRead::ReadEntry(matches_header)
            && retirement_tail_header_rule(Some(row), Some(agent), expected_row, expected_agent, matches_header),
    }
}

pub open spec fn observed_turn_coordinates_result(
    sequence: i64, ordinal: StoredOrdinal, text: StoredValue<&str>, event: TurnEvent, result: bool,
) -> bool {
    match text {
        StoredValue::Absent => stored_turn_read_rule(sequence, ordinal, None, event, result),
        StoredValue::Present(text) => stored_turn_read_rule(sequence, ordinal, Some(text), event, result),
        StoredValue::Malformed => !result,
    }
}

pub open spec fn observed_historical_log_tag_result(
    tag: StoredValue<&str>, result: RetainedRecordRead,
) -> bool {
    match tag {
        StoredValue::Absent => result is Current,
        StoredValue::Malformed => result is Malformed,
        StoredValue::Present(tag) => !(result is Malformed)
            && retained_event_tag_rule(Some(tag), result is Historical),
    }
}

#[verifier::prophetic]
pub open spec fn interrupt_lane_read_ready<T, L, E, F: FnOnce(T) -> Result<L, E>>(
    lane: StoredValue<T>, read: F,
) -> bool {
    lane matches StoredValue::Present(document) ==> {
        &&& read.requires((document,))
        &&& forall |first: Result<L, E>, second: Result<L, E>|
            #[trigger] read.ensures((document,), first)
                && #[trigger] read.ensures((document,), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn observed_interrupt_lane_result<T, L, E, F: FnOnce(T) -> Result<L, E>>(
    lane: StoredValue<T>, read: F, result: Result<Option<Result<L, E>>, ()>,
) -> bool {
    match lane {
        StoredValue::Absent => result == Ok(None),
        StoredValue::Malformed => result is Err,
        StoredValue::Present(document) => result matches Ok(Some(observed))
            && read.ensures((document,), observed),
    }
}

pub open spec fn observed_restart_outcome_result(
    source: StoredValue<RestartOutcomeSource<'_>>, result: RetainedRecordRead,
) -> bool {
    match source {
        StoredValue::Absent | StoredValue::Malformed => result is Malformed,
        StoredValue::Present(source) => {
            if source.stop_present || source.qualified_runtime_present {
                result is Current
            } else {
                !(result is Current) && restart_historical_source_rule(source.historical, result is Historical)
            }
        }
    }
}

}
