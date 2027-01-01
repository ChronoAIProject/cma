use cma_core_store::agent_log_storage::append::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

pub fn only_an_absent_agent_is_missing() {
    let answers = AbsentAgent { other_version: 4u8, missing: 5u8 };
    let other = absent_refusal(true, answers);
    let absent = absent_refusal(false, answers);
    assert(other == 4u8 && absent == 5u8); // checks append_absent_rule with agent_log_append_client::only_an_absent_agent_is_missing in agent_log_append::only_an_absent_agent_is_missing
}

pub fn an_append_repeats_only_what_kept_nothing(passing: bool) {
    let transient = |error: &u8| -> (again: bool) ensures again == passing, { passing };
    let refused: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Refused(1), transient);
    let failed: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Failed(2), transient);
    let stored: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Sent(7, CommitResolution::Committed, Some(9)), transient);
    let again: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Sent(7, CommitResolution::Retry(3), Some(9)), transient);
    let unknown: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Sent(7, CommitResolution::Unknown(3), Some(9)), transient);
    let untimed: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Sent(7, CommitResolution::Unknown(3), None), transient);
    let ended: AppendEnd<u8, u8, u8, u8> = append_end(Attempted::Sent(7, CommitResolution::Failed(3), Some(9)), transient);
    assert(refused == AppendEnd::<u8, u8, u8, u8>::Refuse(1) && failed == (if passing { AppendEnd::<u8, u8, u8, u8>::Again(2) } else { AppendEnd::Unavailable(2) }) && stored == AppendEnd::<u8, u8, u8, u8>::Stored(7) && again == AppendEnd::<u8, u8, u8, u8>::Again(3) && unknown == AppendEnd::<u8, u8, u8, u8>::ReadBack(7, 9, 3) && untimed == AppendEnd::<u8, u8, u8, u8>::Untimed(3) && ended == AppendEnd::<u8, u8, u8, u8>::Unavailable(3)); // checks append_end_rule with agent_log_append_client::an_append_repeats_only_what_kept_nothing in agent_log_append::an_append_repeats_only_what_kept_nothing
}

/// The same inputs have one answer.
proof fn append_end_has_one_answer<T, C, R, D, Call1: FnOnce(&D) -> bool>(
    attempted: Attempted<T, C, R, D>, transient: Call1, one: AppendEnd<T, C, R, D>, other: AppendEnd<T, C, R, D>,
)
    requires
        attempted matches Attempted::Failed(error) ==> cma_core_store::rules::answers_one_result_to(transient, &error),
        append_end_rule(attempted, transient, one),
        append_end_rule(attempted, transient, other),
    ensures
        one == other,
{
}

}
