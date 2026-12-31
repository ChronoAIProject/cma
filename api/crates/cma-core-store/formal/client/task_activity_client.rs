use cma_core_store::agent_task_status::activity::rules::*;
use vstd::prelude::*;

verus! {

fn a_row_from_another_head_is_no_evidence() {
    let same = activity_row_current(Some(7), 7);
    let behind = activity_row_current(Some(6), 7);
    let untyped = activity_row_current(None, 7);
    assert(same && !behind && !untyped); // checks activity_row_rule with task_activity_client::a_row_from_another_head_is_no_evidence in agent_task_activity::evidence_from_another_head_is_ignored
}

fn a_lookup_has_at_most_one_document() {
    let none = evidence_row(0, false);
    let one = evidence_row(1, true);
    let other = evidence_row(1, false);
    let two = evidence_row(2, true);
    assert(none is Absent && one is One && other is Refused && two is Refused); // checks evidence_row_rule with task_activity_client::a_lookup_has_at_most_one_document in agent_task_activity::a_damaged_lookup_leaves_the_activity_unknown
}

fn a_start_belongs_to_the_active_turn(agent: &str, other: &str)
    requires agent@ != other@,
{
    let own = active_start_matches((agent, 5, Some(5)), (agent, 9, 5));
    let foreign = active_start_matches((other, 5, Some(5)), (agent, 9, 5));
    let later = active_start_matches((agent, 10, Some(5)), (agent, 9, 5));
    let turn = active_start_matches((agent, 5, Some(4)), (agent, 9, 5));
    let kind = active_start_matches((agent, 5, None), (agent, 9, 5));
    assert(own && !foreign && !later && !turn && !kind); // checks active_start_rule with task_activity_client::a_start_belongs_to_the_active_turn in agent_task_activity::only_the_active_turn_reports_its_start
}

fn an_unknown_gap_hides_the_activity() {
    let known = activity_evidence(Some(Some(1u64)), Some(None), Some(Some(2u64)));
    let gap = activity_evidence(Some(Some(1u64)), None, Some(None));
    let start = activity_evidence(Some(Some(1u64)), Some(None), None);
    let none = activity_evidence::<u64>(Some(None), Some(None), Some(None));
    assert(known == Some((1u64, None::<u64>, Some(2u64))) && gap is None && start is None && none is None); // checks activity_evidence_rule with task_activity_client::an_unknown_gap_hides_the_activity in agent_task_activity::a_damaged_lookup_leaves_the_activity_unknown
}

}
