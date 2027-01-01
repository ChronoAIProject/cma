use cma_core_store::sandbox_storage::agent_records::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_agent_texts(
    id: &str, owner: &str, sandbox: &str, workspace: &str, worktree: &str,
    key: &str, print: &str, updated: &str, ready: &str, other: &str,
)
    requires other@ != ready@, other@ != id@,
{
    let value = AgentTexts {
        id, owner, sandbox, workspace, worktree,
        creation_key: key, creation_fingerprint: print, updated_at: updated, work_ready_at: ready,
    };
    let stored = AgentTexts {
        id: Some(id), owner: Some(owner), sandbox: Some(sandbox), workspace: Some(workspace), worktree: Some(worktree),
        creation_key: Some(key), creation_fingerprint: Some(print), updated_at: Some(updated), work_ready_at: Some(ready),
    };
    let same = agent_texts_match(stored, value);
    let first = agent_texts_match(AgentTexts { id: Some(other), ..stored }, value);
    let last = agent_texts_match(AgentTexts { work_ready_at: Some(other), ..stored }, value);
    let missing = agent_texts_match(AgentTexts { owner: None, ..stored }, value);
    assert(same && !first && !last && !missing); // checks agent_texts_rule with agent_records_client::check_agent_texts in agent_records::every_text_column_must_equal_the_agent
}

pub fn check_agent_numbers() {
    let value = AgentNumbers { next_fence: 4i64, revision: 9i64, last_seq: 0i64 };
    let same = agent_numbers_match(AgentNumbers { next_fence: Some(4), revision: Some(9), last_seq: Some(0) }, value);
    let fence = agent_numbers_match(AgentNumbers { next_fence: Some(5), revision: Some(9), last_seq: Some(0) }, value);
    let revision = agent_numbers_match(AgentNumbers { next_fence: Some(4), revision: Some(8), last_seq: Some(0) }, value);
    let missing = agent_numbers_match(AgentNumbers { next_fence: Some(4), revision: Some(9), last_seq: None }, value);
    assert(same && !fence && !revision && !missing); // checks agent_numbers_rule with agent_records_client::check_agent_numbers in agent_records::every_number_column_must_equal_the_agent
}

pub fn check_agent_lease(holder: &str, other: &str, at: &str)
    requires holder@ != other@,
{
    let held = HeldLease { holder, fence: 3, expires_at: at };
    let row = StoredLease { holder: LeaseColumn::Text(holder), fence: LeaseColumn::Signed(3), expires_at: LeaseColumn::Text(at) };
    let empty = StoredLease { holder: LeaseColumn::Null, fence: LeaseColumn::Null, expires_at: LeaseColumn::Null };
    let same = agent_lease_matches(row, Some(held));
    let stranger = agent_lease_matches(StoredLease { holder: LeaseColumn::Text(other), ..row }, Some(held));
    let older = agent_lease_matches(StoredLease { fence: LeaseColumn::Signed(2), ..row }, Some(held));
    let free = agent_lease_matches(empty, None);
    let left = agent_lease_matches(StoredLease { fence: LeaseColumn::Signed(3), ..empty }, None);
    let absent = agent_lease_matches(StoredLease { expires_at: LeaseColumn::Missing, ..empty }, None);
    assert(same && !stranger && !older && free && !left && !absent); // checks agent_lease_rule with agent_records_client::check_agent_lease in agent_records::a_lease_equals_its_columns_or_all_are_null
}

pub fn check_stored_shard() {
    let missing = stored_shard_matches(StoredShard::Missing, 37);
    let narrow = stored_shard_matches(StoredShard::Narrow(37), 37);
    let wide = stored_shard_matches(StoredShard::Wide(37), 37);
    let next = stored_shard_matches(StoredShard::Narrow(38), 37);
    let wrapped = stored_shard_matches(StoredShard::Wide(65_573), 37);
    let other = stored_shard_matches(StoredShard::Other, 37);
    assert(missing && narrow && wide && !next && !wrapped && !other); // checks stored_shard_rule with agent_records_client::check_stored_shard in agent_records::a_stored_shard_equals_the_bucket_in_either_width
}

pub fn check_agent_state(pending: bool) {
    let equal = |a: &i64, b: &i64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
    let same = agent_state_matches(Some(&2), &2, Some(pending), pending, Some(&9), &9, equal);
    let older = agent_state_matches(Some(&2), &2, Some(pending), pending, None, &9, equal);
    let status = agent_state_matches(Some(&9), &2, Some(pending), pending, Some(&9), &9, equal);
    let absent_status = agent_state_matches(None, &2, Some(pending), pending, Some(&9), &9, equal);
    let hint = agent_state_matches(Some(&2), &2, Some(!pending), pending, Some(&9), &9, equal);
    let absent = agent_state_matches(Some(&2), &2, None, pending, Some(&9), &9, equal);
    let generation = agent_state_matches(Some(&2), &2, Some(pending), pending, Some(&2), &9, equal);
    assert(same && older && !status && !absent_status && !hint && !absent && !generation); // checks agent_state_rule with agent_records_client::check_agent_state in agent_records::only_the_runtime_generation_may_be_missing
}

/// A stored status or generation has one comparison against the expected value.
proof fn a_stored_pair_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    equal: F, actual: &'a T, expected: &'a T, first: bool, second: bool,
)
    requires
        strict_field_equality(equal, actual, expected),
        equal.ensures((actual, expected), first),
        equal.ensures((actual, expected), second),
    ensures first == second,
{
}

/// The same stored columns and expected fields have one result.
proof fn agent_state_matches_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored_status: Option<&'a T>, status: &'a T, stored_pending: Option<bool>, pending: bool,
    stored_generation: Option<&'a T>, generation: &'a T, equal: F, one: bool, other: bool,
)
    requires
        stored_status matches Some(actual) ==> strict_field_equality(equal, actual, status),
        stored_generation matches Some(actual) ==> strict_field_equality(equal, actual, generation),
        agent_state_rule(stored_status, status, stored_pending, pending, stored_generation, generation, one),
        agent_state_rule(stored_status, status, stored_pending, pending, stored_generation, generation, other),
    ensures one == other,
{
}

pub fn check_turn_policy() {
    let valid = |timeout: &u32| -> (ok: bool) ensures ok == (*timeout > 0) { *timeout > 0 };
    let same = |timeout: &u32, agent: &u32| -> (own: bool) ensures own == (*timeout == *agent) { *timeout == *agent };
    let own = turn_policy(&7, &7, valid, same);
    let other = turn_policy(&7, &8, valid, same);
    let invalid = turn_policy(&0, &8, valid, same);
    assert(own is Ok && other == Err::<(), _>(TurnPolicyRefusal::OtherIncarnation) && invalid == Err::<(), _>(TurnPolicyRefusal::Invalid)); // checks turn_policy_rule with agent_records_client::check_turn_policy in agent_records::an_invalid_turn_policy_is_refused_before_its_incarnation
}

pub fn check_agent_create() {
    let new = agent_create(1, false, 0, 0);
    let later = agent_create(2, false, 0, 0);
    let resolved = agent_create(1, true, 0, 5);
    let live = agent_create(1, false, 1, 5);
    let logged = agent_create(1, false, 0, 5);
    let conflict = Err::<(), _>(AgentCreateRefusal::Conflict);
    let sequence = Err::<(), _>(AgentCreateRefusal::Sequence);
    assert(new is Ok && later == conflict && resolved == conflict && live == conflict && logged == sequence); // checks agent_create_rule with agent_records_client::check_agent_create in agent_records::a_new_agent_starts_at_revision_one_with_an_empty_log
}

fn check_agent_row() {
    let all = AgentRowColumns { texts: true, shard: true, state: true, lease: true, numbers: true };
    let exact = agent_row_agrees(all);
    let texts = agent_row_agrees(AgentRowColumns { texts: false, ..all });
    let shard = agent_row_agrees(AgentRowColumns { shard: false, ..all });
    let state = agent_row_agrees(AgentRowColumns { state: false, ..all });
    let lease = agent_row_agrees(AgentRowColumns { lease: false, ..all });
    let numbers = agent_row_agrees(AgentRowColumns { numbers: false, ..all });
    assert(exact && !texts && !shard && !state && !lease && !numbers); // checks agent_row_rule with agent_records_client::check_agent_row in joined_evidence::one_foreign_group_of_columns_refuses_an_agent_row
}

/// The same timeout and Agent have one answer.
proof fn a_turn_policy_has_one_answer<'a, T, A, V: FnOnce(&'a T) -> bool, F: FnOnce(&'a T, &'a A) -> bool>(
    timeout: &'a T, agent: &'a A, valid: V, same_incarnation: F, one: Result<(), TurnPolicyRefusal>, other: Result<(), TurnPolicyRefusal>,
)
    requires
        turn_policy_checks(timeout, agent, valid, same_incarnation),
        turn_policy_rule(timeout, agent, valid, same_incarnation, one),
        turn_policy_rule(timeout, agent, valid, same_incarnation, other),
    ensures
        one == other,
{
    match (one, other) {
        (Ok(one), Ok(other)) => assert(one == other),
        (Err(one), Err(other)) => assert(one == other),
        _ => {},
    }
}

}

verus! {
    pub fn only_a_signed_column_names_a_fence(number: i64) {
        let signed = signed_column(LeaseColumn::Signed(number));
        let missing = signed_column(LeaseColumn::Missing);
        let null = signed_column(LeaseColumn::Null);
        let text = signed_column(LeaseColumn::Text("7"));
        let other = signed_column(LeaseColumn::Other);
        let ghost exact = signed == Some(number) && missing is None && null is None && text is None && other is None;
        assert(exact); // checks signed_column_rule with agent_records_client::only_a_signed_column_names_a_fence in agent_records::only_a_signed_column_is_a_fence
    }
}
