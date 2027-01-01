use cma_sandbox_domain::store::runtime_activity::rows::*;
use cma_sandbox_domain::store::runtime_activity::{ActivityRowObservation, RuntimeActivityCounter};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_counter_slots() {
    let observed = [(RuntimeActivityCounter::Desktop, Some(5u64)), (RuntimeActivityCounter::Maintenance, None)];
    let slots = counter_slots(&observed);
    proof { reveal_with_fuel(counter_slot, 3); }
    let ghost exact = slots@[0] == Some(Some(5u64)) && slots@[6] == Some(None::<u64>) && slots@[1] is None;
    assert(exact); // checks counter_slots_rule with runtime_activity_rows_client::check_counter_slots in runtime_activity::each_counter_keeps_its_own_slot
}

pub fn check_activity_group(rows: &[ActivityRowObservation<'_>], reversed: &[ActivityRowObservation<'_>])
    requires
        rows@.len() == 2, recorded_row(rows@[0]), recorded_row(rows@[1]),
        rows@[0].id.spec_bytes().len() == 1, rows@[0].id.spec_bytes()[0] == 97,
        rows@[1].id.spec_bytes().len() == 1, rows@[1].id.spec_bytes()[0] == 98,
        reversed@.len() == 2, reversed@[0] == rows@[1], reversed@[1] == rows@[0],
{
    let valid = activity_group_valid(rows);
    let refused = activity_group_valid(reversed);
    proof {
        let a = rows@[0].id.spec_bytes();
        let b = rows@[1].id.spec_bytes();
        assert(a[0] < b[0]);
        assert(ascending_row(rows@, 1));
        assert(!ascending_row(reversed@, 1));
    }
    let ghost exact = valid && !refused;
    assert(exact); // checks activity_group_rule with runtime_activity_rows_client::check_activity_group in runtime_activity::a_collection_is_bounded_ordered_and_valid
}

pub fn check_activity_agents_known(agents: &[ActivityRowObservation<'_>], known: &[ActivityRowObservation<'_>], foreign: &[ActivityRowObservation<'_>])
    requires
        agents@.len() == 1, known@.len() == 1, foreign@.len() == 1,
        known@[0].id@ == agents@[0].id@, foreign@[0].id@ != agents@[0].id@,
{
    let listed = activity_agents_known(agents, known);
    let missing = activity_agents_known(agents, foreign);
    proof {
        assert(agents@[0].id@ == known@[0].id@);
        assert(!listed_agent(agents@, foreign@[0].id@));
    }
    let ghost exact = listed && !missing;
    assert(exact); // checks activity_agents_known_rule with runtime_activity_rows_client::check_activity_agents_known in runtime_activity::lanes_and_logs_name_a_known_agent
}

pub fn check_single_log_row(rows: &[ActivityRowObservation<'_>], repeated: &[ActivityRowObservation<'_>], agent: &str)
    requires
        rows@.len() == 2, rows@[0].id@ == agent@, rows@[0].last_seq == Some(7u64), rows@[1].id@ != agent@,
        repeated@.len() == 2, repeated@[0].id@ == agent@, repeated@[1].id@ == agent@,
{
    let one = single_log_row(rows, agent);
    let two = single_log_row(repeated, agent);
    let none = single_log_row(&[], agent);
    proof {
        assert(rows@[0].id@ == agent@);
        assert(repeated@[0].id@ == agent@ && repeated@[1].id@ == agent@);
    }
    let ghost exact = one == AgentLogRows::Single(Some(7u64)) && two is Repeated && none is Absent;
    assert(exact); // checks single_log_row_rule with runtime_activity_rows_client::check_single_log_row in runtime_activity::a_repeated_log_row_is_seen
}

pub fn check_agent_log_covered(agent: &ActivityRowObservation<'_>, whole: &[ActivityRowObservation<'_>], short: &[ActivityRowObservation<'_>])
    requires
        agent.revision == Some(1u64), agent.last_seq == Some(5u64),
        whole@.len() == 1, whole@[0].id@ == agent.id@, whole@[0].last_seq == Some(5u64),
        short@.len() == 1, short@[0].id@ == agent.id@, short@[0].last_seq == Some(4u64),
{
    let empty: &[ActivityRowObservation<'_>] = &[];
    let covered = agent_log_covered(agent, empty, whole);
    let twice = agent_log_covered(agent, whole, whole);
    let behind = agent_log_covered(agent, empty, short);
    let absent = agent_log_covered(agent, empty, empty);
    proof {
        let one = empty@ + whole@;
        assert(one[0] == whole@[0]);
        assert(only_log_row(one, agent.id@, 0));
        let both = whole@ + whole@;
        assert(both[0].id@ == agent.id@ && both[1].id@ == agent.id@);
        let less = empty@ + short@;
        assert(less[0] == short@[0]);
    }
    let ghost exact = covered && !twice && !behind && !absent;
    assert(exact); // checks agent_log_covered_rule with runtime_activity_rows_client::check_agent_log_covered in runtime_activity::the_log_of_an_agent_ends_at_its_sequence
}

pub open spec fn only_its_own_row(vector: ActivityVectorRows<'_>) -> bool {
    &&& vector.workspaces@.len() == 0 && vector.command_orders@.len() == 0 && vector.commands@.len() == 0
    &&& vector.log_heads@.len() == 0 && vector.log_tails@.len() == 0 && vector.desktop_leases@.len() == 0
    &&& recorded_row(vector.sandbox) && vector.sandbox.revision == Some(1u64) && vector.sandbox.last_seq == Some(0u64)
}

pub fn check_activity_vector(vector: &ActivityVectorRows<'_>, foreign: &ActivityVectorRows<'_>, unlogged: &ActivityVectorRows<'_>)
    requires
        only_its_own_row(*vector), vector.agents@.len() == 0, vector.sandbox.id@ == vector.sandbox_id@,
        only_its_own_row(*foreign), foreign.agents@.len() == 0, foreign.sandbox.id@ != foreign.sandbox_id@,
        only_its_own_row(*unlogged), unlogged.agents@.len() == 1, unlogged.sandbox.id@ == unlogged.sandbox_id@,
        recorded_row(unlogged.agents@[0]), unlogged.agents@[0].last_seq == Some(1u64),
{
    let valid = activity_vector_valid(vector);
    let other = activity_vector_valid(foreign);
    let incomplete = activity_vector_valid(unlogged);
    proof {
        assert(!agent_log_covered_rule(unlogged.agents@[0], unlogged.log_heads@, unlogged.log_tails@, true));
    }
    let ghost exact = valid && !other && !incomplete;
    assert(exact); // checks activity_vector_rule with runtime_activity_rows_client::check_activity_vector in runtime_activity::a_whole_observation_is_checked
}

pub fn check_activity_rows_active(rows: &[ActivityRowObservation<'_>], idle: &[ActivityRowObservation<'_>])
    requires rows@.len() == 2, !rows@[0].active, rows@[1].active, idle@.len() == 1, !idle@[0].active,
{
    let active = activity_rows_active(rows);
    let quiet = !activity_rows_active(idle);
    proof { assert(rows@[1].active); }
    let ghost exact = active && quiet;
    assert(exact); // checks activity_rows_active_rule with runtime_activity_rows_client::check_activity_rows_active in runtime_activity::any_active_row_shows_activity
}

pub fn check_activity_vector_active(idle: &ActivityVectorRows<'_>, busy: &ActivityVectorRows<'_>)
    requires
        only_its_own_row(*idle), idle.agents@.len() == 0, !idle.sandbox.active,
        !busy.sandbox.active, busy.workspaces@.len() == 0, busy.agents@.len() == 0, busy.command_orders@.len() == 0,
        busy.commands@.len() == 0, busy.log_heads@.len() == 0, busy.log_tails@.len() == 0,
        busy.desktop_leases@.len() == 1, busy.desktop_leases@[0].active,
{
    let quiet = !activity_vector_active(idle);
    let active = activity_vector_active(busy);
    proof {
        assert(busy.desktop_leases@[0].active);
    }
    let ghost exact = quiet && active;
    assert(exact); // checks activity_vector_active_rule with runtime_activity_rows_client::check_activity_vector_active in runtime_activity::any_active_row_shows_activity
}

pub fn check_activity_groups_match(left: &[ActivityRowObservation<'_>], right: &[ActivityRowObservation<'_>], changed: &[ActivityRowObservation<'_>])
    requires
        left@.len() == 1, right@.len() == 1, changed@.len() == 1, left@[0] == right@[0],
        changed@[0].revision != left@[0].revision,
{
    let same = activity_groups_match(left, right);
    let drifted = activity_groups_match(left, changed);
    let shorter = activity_groups_match(left, &[]);
    proof {
        assert(same_row(left@, right@, 0));
        assert(!same_row(left@, changed@, 0));
    }
    let ghost exact = same && !drifted && !shorter;
    assert(exact); // checks activity_groups_match_rule with runtime_activity_rows_client::check_activity_groups_match in runtime_activity::a_changed_row_is_a_change
}

pub fn check_activity_vectors_match(left: &ActivityVectorRows<'_>, right: &ActivityVectorRows<'_>, changed: &ActivityVectorRows<'_>)
    requires *left == *right, changed.log_tails@.len() != left.log_tails@.len(),
{
    let same = activity_vectors_match(left, right);
    let drifted = activity_vectors_match(left, changed);
    let ghost exact = same && !drifted;
    assert(exact); // checks activity_vectors_match_rule with runtime_activity_rows_client::check_activity_vectors_match in runtime_activity::a_changed_row_is_a_change
}

} // verus!
