use cma_core_store::agent_log_transcript::rules::log_transcript_opening_rule;
use cma_core_store::agent_log_transcript::rules::log_transcript_opening_answers_once;
use cma_core_store::agent_log_transcript::rules::TranscriptRow;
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

pub fn only_a_named_event_is_kept() {
    let created = is_transcript_kind(TranscriptRow::Created);
    let opened = is_transcript_kind(TranscriptRow::Opened);
    let content = is_transcript_kind(TranscriptRow::Content);
    let other = is_transcript_kind(TranscriptRow::Other);
    assert(created && opened && content && !other); // checks log_transcript_kind_rule with agent_log_transcript_client::only_a_named_event_is_kept in agent_log_legacy_transcript::the_transcript_rules_see_every_event_and_refusal_as_its_own_kind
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

proof fn transcript_opens_returns_one_answer<F: FnOnce() -> bool>(
    first: Option<(u64, TranscriptRow)>,
    conversation: bool,
    opened: F,
    answer: bool,
    alternative: bool,
)
    requires
        log_transcript_opening_answers_once(first, conversation, opened),
        log_transcript_opening_rule(first, conversation, opened, answer),
        log_transcript_opening_rule(first, conversation, opened, alternative),
    ensures
        answer == alternative,
{
}

}
