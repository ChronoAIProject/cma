use cma_core_store::agent_log_segments::ordinary::rules::*;
use cma_core_store::agent_log_segments::transcript_materialize::header::Start;
use vstd::prelude::*;

verus! {

pub fn a_point_is_one_position_of_the_log() {
    let last = point_range(9, 9);
    let zero = point_range(0, 9);
    let later = point_range(10, 9);
    assert(last == Some((8u64, 9u64)) && zero is None && later is None); // checks ordinary_point_rule with ordinary_client::a_point_is_one_position_of_the_log in agent_log_ordinary::a_point_is_one_position_of_the_log
}

pub fn an_answer_has_its_own_start_text_and_end(text: &[u8], empty: &[u8])
    requires text@.len() > 0, empty@.len() == 0,
{
    let own = answer_proved(4, Some(4), Some(text), Some(4));
    let blank = answer_proved(4, Some(4), Some(empty), Some(4));
    let other = answer_proved(4, Some(3), Some(text), Some(4));
    let open = answer_proved(4, Some(4), Some(text), None);
    assert(own && !blank && !other && !open); // checks ordinary_answer_rule with ordinary_client::an_answer_has_its_own_start_text_and_end in agent_log_ordinary::an_answer_is_proved_by_its_own_rows
}

pub fn only_a_current_approval_is_read(id: &str, other: &str)
    requires id@ != other@,
{
    let own = StoredApproval { id, epoch: 3, request: Some(7), turn: Some(4) };
    let current = approval_point(&own, id, 3, Some(4));
    let over = approval_point(&own, id, 4, Some(4));
    let foreign = approval_point(&own, other, 3, Some(4));
    let early = approval_point(&own, id, 2, Some(4));
    let turned = approval_point(&own, id, 3, Some(5));
    assert(current == ApprovalPoint::Read(7) && over is Absent && foreign is Corrupt && early is Corrupt && turned is Corrupt); // checks ordinary_approval_rule with ordinary_client::only_a_current_approval_is_read in agent_log_ordinary::only_a_current_approval_is_read
}

pub fn a_title_needs_a_completed_turn() {
    let facts = TitleFacts { turn: 4, eligible: true, completed: true, owner: Some(5), answer: Some(6), end: Some(7) };
    let open = TitleFacts { turn: 4, eligible: true, completed: false, owner: Some(5), answer: Some(6), end: Some(7) };
    let read = title_points(4, &facts);
    let absent = title_points(4, &open);
    let other = title_points(3, &facts);
    assert(read matches TitlePoints::Read(rows) && rows@ == seq![4u64, 5, 6, 7] && absent is Absent && other is Corrupt); // checks ordinary_title_points_rule with ordinary_client::a_title_needs_a_completed_turn in agent_log_ordinary::a_title_needs_a_completed_turn
}

pub fn a_title_is_proved_by_its_own_rows(at: &str, text: &str) {
    let own = title_proved(Start { sequence: 4, at, origin: None, model: None },
        Some(Start { sequence: 4, at, origin: None, model: None }), (Some(text), Some(text)), Some(4));
    let end = title_proved(Start { sequence: 4, at, origin: None, model: None },
        Some(Start { sequence: 4, at, origin: None, model: None }), (Some(text), Some(text)), Some(5));
    let silent = title_proved(Start { sequence: 4, at, origin: None, model: None },
        Some(Start { sequence: 4, at, origin: None, model: None }), (Some(text), None), Some(4));
    let model = title_proved(Start { sequence: 4, at, origin: None, model: None },
        Some(Start { sequence: 4, at, origin: None, model: Some(text) }), (Some(text), Some(text)), Some(4));
    assert(own && !end && !silent && !model); // checks ordinary_title_rows_rule with ordinary_client::a_title_is_proved_by_its_own_rows in agent_log_ordinary::a_title_is_proved_by_its_own_rows
}

}
