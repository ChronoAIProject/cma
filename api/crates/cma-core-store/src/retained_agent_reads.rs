//! Decide how retained Agent records proceed after a typed storage read.

use crate::agent_log_codec::{
    historical::retained_event_tag,
    turn::{stored_turn_read, StoredOrdinal, TurnEvent},
};
use crate::agent_log_segments::{
    command_evidence::rules::retained_bytes,
    conversation::retirement::rules::{retirement_closes, RetirementFacts},
};
use crate::restart_acceptance_receipt::rules::{historical_source, HistoricalSource};
use crate::sandbox_storage::retirement_log_tail::rules::retirement_tail_header;
use crate::stored_value::{readable, StoredValue};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_agent_reads_spec.rs");

// Rule — Only successfully encoded bytes enter the audit cache budget. Keep any encoding error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    audit_tail_encoding_result(retained, encoded, limit, result),
))]
pub fn audit_tail_encoding<E>(
    retained: usize,
    encoded: Result<usize, E>,
    limit: usize,
) -> Result<Option<usize>, E> {
    match encoded {
        Ok(size) => Ok(retained_bytes(retained, size, limit)),
        Err(error) => Err(error),
    }
}

// Rule — Preserve the earlier closing refusal. An otherwise eligible retirement requires a readable stored status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    observed_retirement_status_result(facts, status, result),
))]
pub fn observed_retirement_status<'a>(
    facts: RetirementFacts<'a>,
    status: StoredValue<&'a str>,
) -> Result<bool, ()> {
    if !retirement_closes(RetirementFacts {
        stored_status: None,
        ..facts
    }) {
        return Ok(false);
    }
    let stored_status = readable(status, ())?;
    Ok(retirement_closes(RetirementFacts {
        stored_status,
        ..facts
    }))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementTailHeaderRead {
    UseLegacy,
    ReadEntry(bool),
    MalformedRowId,
    MalformedAgentId,
}

// Rule — Refuse malformed tail mirrors in field order. Missing mirrors keep the legacy read, while readable mirrors qualify the decoded entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    observed_retirement_header_result(row, agent, expected_row, expected_agent, result),
))]
pub fn observed_retirement_header(
    row: StoredValue<&str>,
    agent: StoredValue<&str>,
    expected_row: &str,
    expected_agent: &str,
) -> RetirementTailHeaderRead {
    use RetirementTailHeaderRead::*;
    let Ok(row) = readable(row, ()) else {
        return MalformedRowId;
    };
    let Ok(agent) = readable(agent, ()) else {
        return MalformedAgentId;
    };
    if row.is_none() || agent.is_none() {
        UseLegacy
    } else {
        ReadEntry(retirement_tail_header(
            row,
            agent,
            expected_row,
            expected_agent,
        ))
    }
}

// Rule — An unreadable turn ID refuses even on an otherwise unindexed row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    observed_turn_coordinates_result(sequence, ordinal, text, event, result),
))]
pub fn observed_turn_coordinates(
    sequence: i64,
    ordinal: StoredOrdinal,
    text: StoredValue<&str>,
    event: TurnEvent,
) -> bool {
    let Ok(turn) = readable(text, ()) else {
        return false;
    };
    stored_turn_read(sequence, ordinal, turn, event)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedRecordRead {
    Current,
    Historical,
    Malformed,
}

// Rule — A missing or ordinary tag uses the current log codec. An unreadable tag refuses before choosing a codec.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    observed_historical_log_tag_result(tag, result),
))]
pub fn observed_historical_log_tag(tag: StoredValue<&str>) -> RetainedRecordRead {
    let Ok(tag) = readable(tag, ()) else {
        return RetainedRecordRead::Malformed;
    };
    if retained_event_tag(tag) {
        RetainedRecordRead::Historical
    } else {
        RetainedRecordRead::Current
    }
}

// Rule — Only a present lane runs the lane decoder. A missing lane keeps the ordinary checked command path.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires interrupt_lane_read_ready(lane, read),
    ensures observed_interrupt_lane_result(lane, read, result),
))]
pub fn observed_interrupt_lane<T, L, E, F>(
    lane: StoredValue<T>,
    read: F,
) -> Result<Option<Result<L, E>>, ()>
where
    F: FnOnce(T) -> Result<L, E>,
{
    match readable(lane, ()) {
        Ok(Some(document)) => Ok(Some(read(document))),
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartOutcomeSource<'a> {
    pub stop_present: bool,
    pub qualified_runtime_present: bool,
    pub historical: HistoricalSource<'a>,
}

// Rule — A typed Stop or qualified runtime selects the current receipt codec. Only the original historical source can select the legacy codec.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    observed_restart_outcome_result(source, result),
))]
pub fn observed_restart_outcome(
    source: StoredValue<RestartOutcomeSource<'_>>,
) -> RetainedRecordRead {
    let StoredValue::Present(source) = source else {
        return RetainedRecordRead::Malformed;
    };
    if source.stop_present || source.qualified_runtime_present {
        RetainedRecordRead::Current
    } else if historical_source(source.historical) {
        RetainedRecordRead::Historical
    } else {
        RetainedRecordRead::Malformed
    }
}
