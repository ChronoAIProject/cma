use cma_core_store::agent_log_storage::append_readback::rules::*;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_turn_is_named_after_its_first_entry() {
    let own = turn_start_valid(4, 4);
    let earlier = turn_start_valid(3, 4);
    let later = turn_start_valid(5, 4);
    assert(own && !earlier && !later); // checks append_turn_start_rule with append_readback_client::a_turn_is_named_after_its_first_entry in agent_log_keyed_append::the_latest_turn_is_the_position_of_its_start
}

pub fn an_agent_stores_no_entry_past_its_position() {
    let own = append_is_stored(4, 4);
    let older = append_is_stored(5, 4);
    let absent = append_is_stored(3, 4);
    assert(own && older && !absent); // checks append_reached_rule with append_readback_client::an_agent_stores_no_entry_past_its_position in agent_log_keyed_append::an_append_is_found_only_as_its_exact_entry
}

pub fn an_append_is_found_only_as_its_exact_entry() {
    let found = append_step((4, 4), (&1u8, &1u8), same);
    let changed = append_step((4, 4), (&2u8, &1u8), same);
    let other = append_step((3, 4), (&1u8, &1u8), same);
    assert(found is Found && changed is Changed && other is Other); // checks append_step_rule with append_readback_client::an_append_is_found_only_as_its_exact_entry in agent_log_keyed_append::an_append_is_found_only_as_its_exact_entry
}

}
