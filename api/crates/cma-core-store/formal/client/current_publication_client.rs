use cma_core_store::agent_log_segments::current_publication::rules::publication_proof_current_rule;
use cma_core_store::agent_log_segments::current_publication::rules::publication_proof_current_answers_once;
use cma_core_store::agent_log_segments::capture_point_context::PointFormat;
use cma_core_store::agent_log_segments::current_publication::rules::*;
use vstd::prelude::*;

verus! {

pub fn only_a_segmented_log_has_publications() {
    let segmented = witness_source(PointFormat::Segmented);
    let legacy = witness_source(PointFormat::Legacy);
    assert(segmented && !legacy); // checks publication_source_rule with current_publication_client::only_a_segmented_log_has_publications in agent_log_segment_readback::a_current_proof_has_one_newest_receipt
}

pub fn a_second_receipt_is_older() {
    let first = witness_step(None, 7);
    let older = witness_step(Some(7), 6);
    let equal = witness_step(Some(7), 7);
    let later = witness_step(Some(7), 8);
    assert(first is Newest && older is Older && equal is Refuse && later is Refuse); // checks publication_witness_step_rule with current_publication_client::a_second_receipt_is_older in agent_log_segment_readback::a_current_proof_has_one_newest_receipt
}

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_proof_serves_its_own_database_and_agent(database: &str, other: &str)
    requires database@ != other@,
{
    let own = proof_current((database, database), (&1u8, &1), same);
    let moved = proof_current((database, other), (&1u8, &1), same);
    let changed = proof_current((database, database), (&1u8, &2), same);
    assert(own && !moved && !changed); // checks publication_proof_current_rule with current_publication_client::a_proof_serves_its_own_database_and_agent in agent_log_segment_readback::a_current_proof_has_one_newest_receipt
}

pub fn a_third_or_a_large_receipt_is_refused() {
    let newest = witness_row_admitted(1, 16, 16);
    let witness = witness_row_admitted(2, 16, 16);
    let third = witness_row_admitted(3, 16, 16);
    let large = witness_row_admitted(1, 17, 16);
    assert(newest && witness && !third && !large); // checks publication_witness_row_rule with current_publication_client::a_third_or_a_large_receipt_is_refused in agent_log_segment_readback::a_current_proof_has_one_newest_receipt
}

proof fn proof_current_returns_one_answer<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    database: (&str, &str),
    agents: (&'a A, &'a A),
    equal: F,
    answer: bool,
    alternative: bool,
)
    requires
        publication_proof_current_answers_once(database, agents, equal),
        publication_proof_current_rule(database, agents, equal, answer),
        publication_proof_current_rule(database, agents, equal, alternative),
    ensures
        answer == alternative,
{
}

}
