use cma_core_store::agent_log_segments::writer_readback::rules::readback_retained_source_rule;
use cma_core_store::agent_log_segments::writer_readback::rules::readback_retained_source_answers_once;
use cma_core_store::agent_log_segments::writer_readback::rules::readback_attempted_row_rule;
use cma_core_store::agent_log_segments::writer_readback::rules::readback_attempted_row_answers_once;
use cma_core_store::agent_log_segments::writer_readback::rules::*;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn every_attempted_row_is_stored_in_order(attempted: &[u8], first: &u8, second: &u8)
    requires attempted@.len() == 2, attempted@[0] == *first, attempted@[1] == *second, *first != *second,
{
    let start = attempted_row(attempted, 0, first, same);
    let next = attempted_row(attempted, 1, second, same);
    let changed = attempted_row(attempted, 0, second, same);
    let extra = attempted_row(attempted, 2, second, same);
    assert(start == Some(1usize) && next == Some(2usize) && changed is None && extra is None); // checks readback_attempted_row_rule with segment_readback_client::every_attempted_row_is_stored_in_order in agent_log_segment_readback::an_attempt_is_settled_only_by_its_own_rows
}

pub fn a_missing_row_settles_nothing() {
    let all = rows_settled(2, 2);
    let missing = rows_settled(1, 2);
    assert(all && !missing); // checks readback_rows_settled_rule with segment_readback_client::a_missing_row_settles_nothing in agent_log_segment_readback::an_attempt_is_settled_only_by_its_own_rows
}

pub fn a_retained_receipt_names_the_stored_agent(agent: &str, other: &str, incarnation: &str)
    requires agent@ != other@,
{
    let own = retained_source(&1u8, &1, same, (agent, agent), (incarnation, incarnation));
    let changed = retained_source(&1u8, &2, same, (agent, agent), (incarnation, incarnation));
    let foreign = retained_source(&1u8, &1, same, (other, agent), (incarnation, incarnation));
    let recreated = retained_source(&1u8, &1, same, (agent, agent), (other, agent));
    assert(own && !changed && !foreign && !recreated); // checks readback_retained_source_rule with segment_readback_client::a_retained_receipt_names_the_stored_agent in agent_log_segment_readback::a_retained_receipt_reads_its_exact_range
}

pub fn a_receipt_has_a_bounded_range() {
    let one = retained_rows(4, 5);
    let none = retained_rows(4, 4);
    let widest = retained_rows(0, 65_535);
    let beyond = retained_rows(0, 65_536);
    let reversed = retained_rows(5, 4);
    let ghost read = one == Some(RetainedRows { count: 1, limit: 1 }) && none == Some(RetainedRows { count: 0, limit: 1 })
        && widest == Some(RetainedRows { count: 65_535, limit: 65_535 });
    assert(read && beyond is None && reversed is None); // checks readback_retained_rows_rule with segment_readback_client::a_receipt_has_a_bounded_range in agent_log_segment_readback::a_retained_receipt_reads_its_exact_range
}

pub fn a_row_has_the_time_of_its_receipt(time: &str, later: &str)
    requires time@ != later@,
{
    let own = recorded_time(time, time);
    let other = recorded_time(later, time);
    assert(own && !other); // checks readback_recorded_time_rule with segment_readback_client::a_row_has_the_time_of_its_receipt in agent_log_segment_readback::a_retained_receipt_reads_its_exact_range
}

fn a_legacy_log_retains_no_publication() {
    let legacy = retained_log_applies(true, || -> (r: Result<bool, u8>) requires false { Ok(true) });
    let own = retained_log_applies(false, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) });
    let other = retained_log_applies(false, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) });
    let unread = retained_log_applies(false, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(7) { Err(7) });
    assert(legacy == Ok::<bool, u8>(false) && own == Ok::<bool, u8>(true) && other == Ok::<bool, u8>(false) && unread == Err::<bool, u8>(7)); // checks readback_retained_log_rule with segment_readback_client::a_legacy_log_retains_no_publication in joined_evidence::a_legacy_row_is_not_decoded_for_a_receipt
}

/// The same row has one answer, an error included.
proof fn a_retained_log_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
    legacy: bool, source: F, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        readback_source_answers(legacy, source),
        readback_retained_log_rule(legacy, source, one),
        readback_retained_log_rule(legacy, source, other),
    ensures
        one == other,
{
}

proof fn attempted_row_returns_one_answer<'a, E: 'a, F: Fn(&'a E, &'a E) -> bool>(
    attempted: Seq<E>,
    offset: usize,
    observed: &'a E,
    equal: F,
    answer: Option<usize>,
    alternative: Option<usize>,
)
    requires
        readback_attempted_row_answers_once(attempted, offset, observed, equal),
        readback_attempted_row_rule(attempted, offset, observed, equal, answer),
        readback_attempted_row_rule(attempted, offset, observed, equal, alternative),
    ensures
        answer == alternative,
{
}

proof fn retained_source_returns_one_answer<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A,
    current: &'a A,
    equal: F,
    owner: (&str, &str),
    incarnation: (&str, &str),
    answer: bool,
    alternative: bool,
)
    requires
        readback_retained_source_answers_once(stored, current, equal),
        readback_retained_source_rule(stored, current, equal, owner, incarnation, answer),
        readback_retained_source_rule(stored, current, equal, owner, incarnation, alternative),
    ensures
        answer == alternative,
{
}

}
