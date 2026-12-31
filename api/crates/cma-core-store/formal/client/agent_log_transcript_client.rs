use cma_core_store::agent_log_transcript::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_transcript_row_follows_in_its_agent(agent: &str, other: &str)
    requires agent@ != other@,
{
    let first = transcript_row(agent, agent, 1, None, 9, TranscriptRow::Created);
    let next = transcript_row(agent, agent, 4, Some(3), 9, TranscriptRow::Content);
    let foreign = transcript_row(agent, other, 4, Some(3), 9, TranscriptRow::Content);
    let zero = transcript_row(agent, agent, 0, None, 9, TranscriptRow::Created);
    let repeated = transcript_row(agent, agent, 3, Some(3), 9, TranscriptRow::Content);
    let later = transcript_row(agent, agent, 10, Some(3), 9, TranscriptRow::Content);
    let hidden = transcript_row(agent, agent, 4, Some(3), 9, TranscriptRow::Other);
    assert(first && next && !foreign && !zero && !repeated && !later && !hidden); // checks log_transcript_row_rule with agent_log_transcript_client::a_transcript_row_follows_in_its_agent in agent_log_legacy_transcript::a_legacy_transcript_needs_its_own_ordered_rows
}

fn opened() -> (found: bool)
    ensures found,
{
    true
}

fn unopened() -> (found: bool)
    ensures !found,
{
    false
}

pub fn a_transcript_starts_with_its_creation() {
    let idle = transcript_opens(Some((1, TranscriptRow::Created)), false, unopened);
    let conversation = transcript_opens(Some((1, TranscriptRow::Created)), true, opened);
    let missing = transcript_opens(Some((1, TranscriptRow::Created)), true, unopened);
    let late = transcript_opens(Some((2, TranscriptRow::Created)), false, opened);
    let other = transcript_opens(Some((1, TranscriptRow::Content)), false, opened);
    let empty = transcript_opens(None, false, opened);
    assert(idle && conversation && !missing && !late && !other && !empty); // checks log_transcript_opening_rule with agent_log_transcript_client::a_transcript_starts_with_its_creation in agent_log_legacy_transcript::a_legacy_transcript_needs_its_own_ordered_rows
}

pub fn only_damage_or_a_full_read_falls_back() {
    let corrupt = falls_back(RowRefusal::Corrupt, false);
    let changed = falls_back(RowRefusal::Conflict, true);
    let full = falls_back(RowRefusal::Exceeded, true);
    let row = falls_back(RowRefusal::Exceeded, false);
    let other = falls_back(RowRefusal::Other, true);
    assert(corrupt && changed && full && !row && !other); // checks log_transcript_fallback_rule with agent_log_transcript_client::only_damage_or_a_full_read_falls_back in agent_log_legacy_transcript::a_legacy_transcript_needs_its_own_ordered_rows
}

}
