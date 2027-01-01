use cma_core_store::agent_worker_store::due_work::rules::*;
use vstd::prelude::*;

verus! {

fn only_a_search_for_every_agent_uses_the_hint() {
    let every = search_unrestricted(StartupReach::Every, false);
    let cooling = search_unrestricted(StartupReach::Every, true);
    let without = search_unrestricted(StartupReach::Without, false);
    let one = search_unrestricted(StartupReach::One, false);
    assert(every && !cooling && !without && !one); // checks due_search_rule with agent_due_work_client::only_a_search_for_every_agent_uses_the_hint in agent_due_work::only_a_search_for_every_agent_uses_the_hint
}

fn only_a_known_empty_collection_ends_the_search() {
    let empty = search_is_empty(StartupReach::Every, false, true);
    let unknown = search_is_empty(StartupReach::Every, false, false);
    let cooling = search_is_empty(StartupReach::Every, true, true);
    let without = search_is_empty(StartupReach::Without, false, true);
    let one = search_is_empty(StartupReach::One, false, true);
    assert(empty && !unknown && !cooling && !without && !one); // checks due_search_empty_rule with agent_due_work_client::only_a_known_empty_collection_ends_the_search in agent_due_work::only_a_known_empty_collection_ends_the_search
}

fn an_owned_search_has_a_time_limit_only_with_hints() {
    let all = discovery_reader(None::<u8>, true);
    let owned = discovery_reader(Some(7u8), false);
    let limited = discovery_reader(Some(7u8), true);
    assert(all is Every && owned == DiscoveryReader::Owned(7u8) && limited == DiscoveryReader::OwnedInTime(7u8)); // checks due_reader_rule with agent_due_work_client::an_owned_search_has_a_time_limit_only_with_hints in agent_due_work::an_owned_search_has_a_time_limit_only_with_hints
}

}
