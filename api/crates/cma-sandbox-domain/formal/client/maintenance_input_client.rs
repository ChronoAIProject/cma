use cma_sandbox_domain::inventory::*;
use cma_sandbox_domain::pause::{idle_minutes, idle_minutes_rule, unrefused_pause, unrefused_pause_rule, QuietRefusal};
use cma_types::resource_access::has_non_whitespace;
use cma_types::CoreError;
use vstd::prelude::*;

verus! {

pub fn check_unrefused_pause() {
    let admitted = unrefused_pause::<QuietRefusal>(Some(None));
    let refused = unrefused_pause(Some(Some(QuietRefusal::OpenSession)));
    let unknown_time = unrefused_pause::<QuietRefusal>(None);
    let ghost exact = admitted && !refused && !unknown_time;
    assert(exact); // checks unrefused_pause_rule with maintenance_input_client::check_unrefused_pause in maintenance_inputs::a_pause_needs_a_known_time_and_no_refusal
}

pub fn check_idle_minutes() {
    let none = idle_minutes(59);
    let hour = idle_minutes(3_600);
    let rounded = idle_minutes(3_659);
    let ghost exact = none == 0 && hour == 60 && rounded == 60;
    assert(exact); // checks idle_minutes_rule with maintenance_input_client::check_idle_minutes in maintenance_inputs::the_notice_names_whole_minutes
}

pub fn check_runtime_entry(named: &RuntimeEntry, unnamed: &RuntimeEntry, unused: &RuntimeEntry)
    requires
        has_non_whitespace(named.runtime_id@), named.generation == 1,
        !has_non_whitespace(unnamed.runtime_id@), unnamed.generation == 1,
        has_non_whitespace(unused.runtime_id@), unused.generation == 0,
{
    let accepted = runtime_entry_valid(named);
    let without_id = runtime_entry_valid(unnamed);
    let without_generation = runtime_entry_valid(unused);
    let ghost exact = accepted && !without_id && !without_generation;
    assert(exact); // checks runtime_entry_rule with maintenance_input_client::check_runtime_entry in maintenance_inputs::a_runtime_entry_needs_a_name_and_a_generation
}

spec fn invalid_request(error: CoreError, text: Seq<char>) -> bool {
    match error { CoreError::InvalidRequest(found) => found@ == text, _ => false }
}

spec fn invalid_state(error: CoreError, text: Seq<char>) -> bool {
    match error { CoreError::InvalidState(found) => found@ == text, _ => false }
}

pub fn check_inventory_error() {
    let time = inventory_error(InventoryRefusal::Time);
    let entry = inventory_error(InventoryRefusal::Entry);
    let repeated = inventory_error(InventoryRefusal::Repeated);
    let ghost exact = invalid_request(time, "runtime inventory requires an observation time"@)
        && invalid_request(entry, "runtime inventory entries require an id and positive generation"@)
        && invalid_state(repeated, "runtime inventory repeated an identity and generation"@);
    assert(exact); // checks inventory_error_rule with maintenance_input_client::check_inventory_error in maintenance_inputs::each_inventory_refusal_keeps_its_error
}

pub fn check_inventory_refusal(at: &str, blank: &str, once: &[RuntimeEntry], twice: &[RuntimeEntry])
    requires
        has_non_whitespace(at@), !has_non_whitespace(blank@),
        once@.len() == 1, named_runtime(once@[0]),
        twice@.len() == 2, named_runtime(twice@[0]), named_runtime(twice@[1]), same_runtime(twice@[0], twice@[1]),
{
    let accepted = inventory_refusal(at, once);
    let untimed = inventory_refusal(blank, twice);
    let repeated = inventory_refusal(at, twice);
    proof {
        assert(named_runtime(twice@[0]) && named_runtime(twice@[1]));
        assert(same_runtime(twice@[0], twice@[1]));
    }
    let ghost exact = accepted is None && untimed == Some(InventoryRefusal::Time) && repeated == Some(InventoryRefusal::Repeated);
    assert(exact); // checks inventory_refusal_rule with maintenance_input_client::check_inventory_refusal in maintenance_inputs::an_inventory_is_refused_in_a_fixed_order
}

} // verus!
