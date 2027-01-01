use cma_core_store::agent_log_segments::startup_failure::projection::rules::*;
use cma_sandbox_domain::status::WorktreeStatus;
use vstd::prelude::*;

verus! {

pub fn a_starting_agent_is_written_with_its_log() {
    let segments = starting_write(true, 0);
    let revision = starting_write(false, 0);
    let rows = starting_write(false, 1);
    assert(segments == StartingWrite::Segments && revision == StartingWrite::Revision && rows == StartingWrite::Rows); // checks startup_write_rule with agent_startup_projection_client::a_starting_agent_is_written_with_its_log in agent_startup_projection::a_starting_change_is_written_with_its_log
}

pub fn an_end_records_its_open_request(digest: &[u8], other: &[u8])
    requires digest@.len() == 64, forall|i: int| 0 <= i < 64 ==> #[trigger] digest@[i] == 0x61, other@.len() == 64, other@[63] == 0x67,
{
    let absent = digest_recorded(StoredDigest::Absent);
    let none = digest_recorded(StoredDigest::Null);
    let own = digest_recorded(StoredDigest::Text(digest));
    let damaged = digest_recorded(StoredDigest::Text(other));
    assert(!absent && none && own && !damaged); // checks startup_digest_rule with agent_startup_projection_client::an_end_records_its_open_request in agent_startup_projection::an_end_records_its_open_request
}

pub fn an_end_leaves_nothing_of_its_startup(held: bool) {
    let equal = |recorded: &u8, reservation: &u8| -> (same: bool) ensures same == held, { held };
    let removed = StartupRemains { open_request: false, open_receiver: false, skills: false, skill_refusal: false, checkout_refusal: false };
    let ended = startup_ended(&1u8, &1u8, removed, equal);
    let open = startup_ended(&1u8, &1u8, StartupRemains { open_request: true, ..removed }, equal);
    let refused = startup_ended(&1u8, &1u8, StartupRemains { checkout_refusal: true, ..removed }, equal);
    assert(ended == held && !open && !refused); // checks startup_ended_rule with agent_startup_projection_client::an_end_leaves_nothing_of_its_startup in agent_startup_projection::an_end_leaves_nothing_of_its_startup
}

pub fn recorded_skills_never_change_a_claim(held: bool) {
    let equal = |claimed: &u8, recorded: &u8| -> (same: bool) ensures same == held, { held };
    let completed = recorded_skills_fit(None, &1u8, equal);
    let claimed = recorded_skills_fit(Some(&1u8), &1u8, equal);
    assert(completed && claimed == held); // checks startup_skills_rule with agent_startup_projection_client::recorded_skills_never_change_a_claim in agent_startup_projection::recorded_skills_never_change_claimed_ones
}

pub fn an_absent_row_was_not_written(held: bool) {
    let equal = |stored: &u8, expected: &u8| -> (same: bool) ensures same == held, { held };
    let absent = row_written(None, &1u8, equal);
    let stored = row_written(Some(&1u8), &1u8, equal);
    assert(!absent && stored == held); // checks startup_written_rule with agent_startup_projection_client::an_absent_row_was_not_written in agent_startup_projection::an_absent_row_was_not_written
}

pub fn a_receipt_needs_its_settled_operation(own: bool, settled: bool) {
    let equal = |stored: &u8, expected: &u8| -> (same: bool) ensures same == own, { own };
    let named = |stored: &u8, expected: &u8| -> (same: bool) ensures same == settled, { settled };
    let absent = receipt_fits((&1u8, &1u8), (None, Some(&1u8)), equal, named);
    let stored = receipt_fits((&1u8, &1u8), (Some(&1u8), Some(&1u8)), equal, named);
    assert(!absent && stored == (own && settled)); // checks startup_end_receipt_rule with agent_startup_projection_client::a_receipt_needs_its_settled_operation in agent_startup_projection::a_receipt_needs_its_settled_operation
}

pub fn only_a_worktree_in_creation_fails_with_its_startup() {
    let creating = worktree_may_fail(WorktreeStatus::Creating);
    let ready = worktree_may_fail(WorktreeStatus::Ready);
    let removed = worktree_may_fail(WorktreeStatus::Removed);
    assert(creating && !ready && !removed); // checks startup_worktree_rule with agent_startup_projection_client::only_a_worktree_in_creation_fails_with_its_startup in agent_startup_projection::only_a_worktree_in_creation_fails_with_its_startup
}

pub fn a_first_message_keeps_its_binding(held: bool) {
    let equal = |stored: &u8, claimed: &u8| -> (same: bool) ensures same == held, { held };
    let none = binding_kept(None::<&u8>, None, equal);
    let gained = binding_kept(Some(&1u8), None, equal);
    let lost = binding_kept(None, Some(&1u8), equal);
    let kept = binding_kept(Some(&1u8), Some(&1u8), equal);
    assert(none && !gained && !lost && kept == held); // checks startup_message_binding_rule with agent_startup_projection_client::a_first_message_keeps_its_binding in agent_startup_projection::a_first_message_keeps_its_claimed_binding
}

/// The same inputs have one answer.
proof fn binding_kept_has_one_answer<B, Call2: FnOnce(&B, &B) -> bool>(
    held: Option<&B>, claimed: Option<&B>, same: Call2, one: bool, other: bool,
)
    requires
        held matches Some(stored) ==> claimed matches Some(named) ==> cma_core_store::rules::answers_one_result_for(same, stored, named),
        startup_message_binding_rule(held, claimed, same, one),
        startup_message_binding_rule(held, claimed, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn startup_ended_has_one_answer<D, Call3: FnOnce(&D, &D) -> bool>(
    recorded: &D, reservation: &D, remains: StartupRemains, same: Call3, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result_for(same, recorded, reservation),
        startup_ended_rule(recorded, reservation, remains, same, one),
        startup_ended_rule(recorded, reservation, remains, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn recorded_skills_fit_has_one_answer<S, Call2: FnOnce(&S, &S) -> bool>(
    claimed: Option<&S>, recorded: &S, same: Call2, one: bool, other: bool,
)
    requires
        claimed matches Some(named) ==> cma_core_store::rules::answers_one_result_for(same, named, recorded),
        startup_skills_rule(claimed, recorded, same, one),
        startup_skills_rule(claimed, recorded, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn row_written_has_one_answer<T, Call2: FnOnce(&T, &T) -> bool>(
    stored: Option<&T>, expected: &T, same: Call2, one: bool, other: bool,
)
    requires
        stored matches Some(row) ==> cma_core_store::rules::answers_one_result_for(same, row, expected),
        startup_written_rule(stored, expected, same, one),
        startup_written_rule(stored, expected, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn receipt_fits_has_one_answer<D, B, Call2: FnOnce(&D, &D) -> bool, Call3: FnOnce(&B, &B) -> bool>(
    receipt: (&D, &D), operation: (Option<&B>, Option<&B>), same_receipt: Call2, same_operation: Call3, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result_for(same_receipt, receipt.0, receipt.1),
        operation.0 matches Some(stored) ==> operation.1 matches Some(named)
            ==> cma_core_store::rules::answers_one_result_for(same_operation, stored, named),
        startup_end_receipt_rule(receipt, operation, same_receipt, same_operation, one),
        startup_end_receipt_rule(receipt, operation, same_receipt, same_operation, other),
    ensures
        one == other,
{
}

} // verus!
